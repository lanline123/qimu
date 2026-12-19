//! Reverse references (backrefs) for one page entity: the
//! impact-analysis base behind "editing this shared page
//! touches what, exactly?" (line C1, 我方新增 — no original
//! counterpart; the standing surface only ever showed the
//! bare reference count, see `Page::reference_count`).
//!
//! One read, `Store::page_backrefs`, walks every layer that
//! can present the entity, in presentation order:
//!
//! 1. module versions — every live reference row
//!    (`module_page_references`), grouped by version, trash
//!    and consumption state named rather than filtered out
//!    (the media-impact caliber: their references stand, a
//!    restore presents the same shared entity);
//! 2. assemblies — `module_assembly_pages` rows naming the
//!    entity directly;
//! 3. indexes — every branch head's resolved entries (the
//!    working face) plus the pin board's resolved entries
//!    (the published face), through the same unified
//!    resolution chain the faces themselves read
//!    (`read_index_entries_resolved_for_language` /
//!    `read_index_pins_resolved_for_language`), never a
//!    re-implementation of it;
//! 4. showroom （演示） — canon-anchored rows, presented
//!    exactly as `read_showroom_canon_entries` presents
//!    them (pin board first, anchored commit second);
//! 5. products — canonical ppt materials
//!    (`module_index` / `module_version` / `showroom`
//!    ref kinds, the `product_material_pages` caliber);
//! 6. shares — `shares` / `link_shares` rows whose source
//!    object (index / showroom / product) is itself a hit
//!    above, with the recipient set expanded by the standing
//!    `Store::share_recipients` (target user, department
//!    subtree, group members, code claimers, library savers,
//!    minus dismissals) — not a second expansion written
//!    here.
//!
//! Caliber notes, stated once so no caller has to guess:
//!
//! - A follow-latest index entry presents a *different*
//!   version per display language (ruling 2026-12-06
//!   00:09), so a working-face latest entry is tested
//!   against every version it can present: for each
//!   language the module's active formal versions carry,
//!   `latest_active_formal_version_for_language`. Testing
//!   only the base-language resolution would miss the
//!   index in every other language. Fixed entries and pin
//!   boards present one resolved identity; that identity
//!   alone is tested. A hit records the presented
//!   version(s) that contain the page and the language
//!   group(s) it stands in there — an entry whose resolved
//!   version holds the page only in another language still
//!   counts, because that language's presentation shows it.
//! - Historical index commits are not scanned: heads and
//!   pin boards are what present today. The version layer
//!   still names every version holding a reference,
//!   historical entries included by construction.
//! - Legacy anchors cannot name a canonical page entity
//!   (showroom rows without `canon_index_id`, product
//!   materials of ref kind `deck` / `index`, shares of
//!   other item kinds): they are counted in the
//!   `legacy_*` fields, never silently dropped and never
//!   guessed into a hit.
//! - Everything is read from the one database this `Store`
//!   opened. On the organization server that is the
//!   authoritative share/showroom/product record; in a
//!   local library those tables hold only what the library
//!   itself carries, so a local zero for shares means "no
//!   share rows in this library", not "nobody received
//!   it". Callers presenting recipient counts to a user
//!   must keep that scope honest.
//! - A layer whose tables are absent (a bare canonical
//!   connection in tests) is named in `unavailable_layers`
//!   instead of failing the whole read; a single broken
//!   index/showroom/product/share lands in `layer_errors`
//!   and the rest of the report still stands. Pure read:
//!   nothing is written, resolved or repaired.

use super::*;
use std::collections::{BTreeSet, HashMap, HashSet};

/// One reference row of the page entity inside one version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackrefReference {
    pub reference_id: String,
    pub language: String,
    pub position: i64,
    pub provenance: String,
}

/// One module version holding at least one reference to
/// the page entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackrefVersion {
    pub module_id: String,
    pub module_name: String,
    pub version_id: String,
    pub kind: VersionKind,
    pub number: Option<String>,
    pub name: String,
    /// In the recycle bin (its references still stand).
    pub trashed: bool,
    /// Its whole module is in the recycle bin.
    pub module_trashed: bool,
    /// Consumed by a merge; the tombstone chain leads to
    /// the survivor version.
    pub consumed: bool,
    /// Language groups of this version the page stands in.
    pub languages: Vec<String>,
    pub references: Vec<BackrefReference>,
}

/// One lightweight assembly （手工拼装） naming the entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackrefAssembly {
    pub assembly_id: String,
    pub name: String,
    pub positions: Vec<i64>,
}

/// One presented entry (index working/published face,
/// showroom deck, product material) whose resolved
/// version(s) contain the page entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackrefEntryHit {
    /// "working" (a branch head), "published" (a pin
    /// board), "showroom" or "product".
    pub face: String,
    /// The branch whose head produced a working-face hit;
    /// empty for the other faces.
    pub branch: String,
    /// True when `branch` is the index's default branch
    /// ("main", else its first branch — the
    /// `find_duplicate_index_for_deck` caliber).
    pub default_branch: bool,
    pub position: i64,
    pub module_id: String,
    /// The entry follows the module's latest formal
    /// version per language (working face only; a pin
    /// board freezes identities, so its hits are never
    /// latest even when the frozen policy says so).
    pub latest: bool,
    /// The language the base-order resolution landed in.
    pub presented_language: String,
    /// Presented version(s) containing the page: one for a
    /// fixed/pinned entry, possibly several for a
    /// follow-latest entry (one per display language).
    pub version_ids: Vec<String>,
    /// Language groups the page stands in across
    /// `version_ids`.
    pub page_languages: Vec<String>,
}

/// One index presenting the page on at least one face.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackrefIndex {
    pub index_id: String,
    pub index_name: String,
    pub hits: Vec<BackrefEntryHit>,
}

/// One canon-anchored showroom row （演示） presenting the
/// page. Trashed and non-live rows are included and
/// flagged, never filtered: a restore / re-publish
/// presents the same entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackrefShowroom {
    pub showroom_id: String,
    pub title: String,
    pub state: String,
    pub scope: String,
    pub canon_index_id: String,
    pub trashed: bool,
    pub hits: Vec<BackrefEntryHit>,
}

/// One canonical ppt material of a product presenting
/// the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackrefProductMaterial {
    pub material_id: String,
    pub title: String,
    /// "module_index", "module_version" or "showroom".
    pub ref_kind: String,
    pub ref_id: String,
    pub hits: Vec<BackrefEntryHit>,
}

/// One product presenting the page through at least one
/// material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackrefProduct {
    pub product_id: String,
    pub product_name: String,
    pub status: String,
    pub origin: String,
    pub trashed: bool,
    pub materials: Vec<BackrefProductMaterial>,
}

/// One share whose source object presents the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackrefShare {
    pub share_id: String,
    /// "module_index" / "showroom" / "product".
    pub item_kind: String,
    pub item_id: String,
    pub title: String,
    pub from_user: String,
    pub target_kind: String,
    pub target_id: String,
    pub expires_ms: i64,
    pub expired: bool,
    /// The standing recipient expansion
    /// (`Store::share_recipients`); empty for an expired
    /// share, which no longer delivers updates.
    pub recipients: Vec<String>,
}

/// One link share whose follow source presents the page.
/// The token hash is deliberately not carried: counts and
/// claimers are the impact facts, the hash is a credential
/// surrogate no dialog needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackrefLinkShare {
    pub title: String,
    pub from_user: String,
    /// "module_index" / "showroom" / "product".
    pub source_kind: String,
    pub source_id: String,
    pub expires_ms: i64,
    pub expired: bool,
    /// Recorded claimers (`link_share_claims`); empty for
    /// an expired link.
    pub recipients: Vec<String>,
}

/// The share layer: every share presenting the page, and
/// the distinct people a follow-latest update would reach.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackrefShares {
    pub shares: Vec<BackrefShare>,
    pub link_shares: Vec<BackrefLinkShare>,
    /// Distinct recipients across both forms, sorted.
    pub recipients: Vec<String>,
}

/// Headline counts, one per layer, so a dialog can state
/// the impact without walking the detail lists. Every
/// count is derived from the lists beside it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageBackrefCounts {
    /// Live reference rows across all versions — the same
    /// number `Page::reference_count` carries.
    pub references: i64,
    pub versions: i64,
    pub formal_versions: i64,
    pub draft_versions: i64,
    pub trashed_versions: i64,
    pub modules: i64,
    pub assemblies: i64,
    /// Indexes presenting the page on any branch head.
    pub indexes: i64,
    /// Indexes presenting it on the default branch head.
    pub default_branch_indexes: i64,
    /// Indexes presenting it on the published pin board.
    pub published_indexes: i64,
    pub showroom: i64,
    pub live_showroom: i64,
    pub products: i64,
    pub shares: i64,
    pub link_shares: i64,
    /// Distinct share recipients (both forms).
    pub share_recipients: i64,
}

/// The full reverse-reference report for one page entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageBackrefs {
    pub page_id: String,
    /// False when no such page entity exists; every list
    /// is then empty (a missing entity is a fact, not an
    /// error).
    pub exists: bool,
    pub counts: PageBackrefCounts,
    pub versions: Vec<BackrefVersion>,
    pub assemblies: Vec<BackrefAssembly>,
    pub indexes: Vec<BackrefIndex>,
    pub showroom: Vec<BackrefShowroom>,
    pub products: Vec<BackrefProduct>,
    pub shares: BackrefShares,
    /// Legacy anchors that cannot name a canonical page
    /// entity, counted so the gap is visible: showroom
    /// rows without a canon anchor, product materials of
    /// ref kind `deck`/`index`, shares/link shares of
    /// other kinds. These are library-wide counts, not
    /// per-page hits.
    pub legacy_showroom: i64,
    pub legacy_product_materials: i64,
    pub legacy_shares: i64,
    /// Layers skipped because their tables are absent from
    /// this database ("showroom" / "products" / "shares").
    pub unavailable_layers: Vec<String>,
    /// Per-object failures that degraded one entry of one
    /// layer instead of the whole read.
    pub layer_errors: Vec<String>,
}

fn table_exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        params![name],
        |r| r.get(0),
    )
}

fn trashed_object_ids(
    conn: &Connection,
    kind: &str,
) -> rusqlite::Result<HashSet<String>> {
    if !table_exists(conn, "trash_items")? {
        return Ok(HashSet::new());
    }
    let mut stmt = conn.prepare(
        "SELECT object_id FROM trash_items WHERE kind=?1",
    )?;
    let rows = stmt.query_map(params![kind], |r| r.get::<_, String>(0))?;
    rows.collect()
}

/// The versions a follow-latest entry of this module can
/// present, one per display language the module's active
/// formal versions carry. Cached per module for the read.
fn latest_candidate_versions(
    conn: &Connection,
    module_id: &str,
    base_languages: &[String],
    cache: &mut HashMap<String, Vec<String>>,
) -> rusqlite::Result<Vec<String>> {
    if let Some(hit) = cache.get(module_id) {
        return Ok(hit.clone());
    }
    let mut stmt = conn.prepare(
        "SELECT DISTINCT lc.language FROM module_versions v
         JOIN module_language_contents lc ON lc.version_id=v.id
         WHERE v.module_id=?1 AND v.kind='formal'
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=v.id)
         ORDER BY lc.language",
    )?;
    let languages = stmt
        .query_map(params![module_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut out: Vec<String> = Vec::new();
    for language in &languages {
        if let Some(resolution) =
            latest_active_formal_version_for_language(conn, module_id, language, base_languages)?
        {
            if !out.contains(&resolution.version.id) {
                out.push(resolution.version.id);
            }
        }
    }
    cache.insert(module_id.to_string(), out.clone());
    Ok(out)
}

/// Test resolved entries against the page: an entry hits
/// when a version it presents holds a reference to the
/// entity. `expand_latest` is set only where the face
/// itself follows latest at read time (branch heads, a
/// showroom's anchored-commit fallback, a product's index
/// material); pin boards freeze identities and never
/// expand.
#[allow(clippy::too_many_arguments)]
fn entry_hits(
    conn: &Connection,
    entries: &[ModuleIndexEntry],
    face: &str,
    branch: &str,
    default_branch: bool,
    expand_latest: bool,
    base_languages: &[String],
    version_languages: &HashMap<String, BTreeSet<String>>,
    latest_cache: &mut HashMap<String, Vec<String>>,
) -> rusqlite::Result<Vec<BackrefEntryHit>> {
    let mut hits = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        let latest = expand_latest && entry_policy_is_latest(&entry.policy_json);
        let module_id = match get_version(conn, &entry.version_id)? {
            Some(version) => version.module_id,
            None => serde_json::from_str::<serde_json::Value>(&entry.entry_json)
                .ok()
                .and_then(|value| {
                    value
                        .get("module_id")
                        .and_then(|id| id.as_str())
                        .map(str::to_string)
                })
                .unwrap_or_default(),
        };
        let candidates = if latest && !module_id.is_empty() {
            let mut all = latest_candidate_versions(conn, &module_id, base_languages, latest_cache)?;
            if !all.contains(&entry.version_id) {
                all.push(entry.version_id.clone());
            }
            all
        } else {
            vec![entry.version_id.clone()]
        };
        let mut version_ids: Vec<String> = Vec::new();
        let mut page_languages: BTreeSet<String> = BTreeSet::new();
        for candidate in candidates {
            if let Some(languages) = version_languages.get(&candidate) {
                version_ids.push(candidate);
                page_languages.extend(languages.iter().cloned());
            }
        }
        if !version_ids.is_empty() {
            hits.push(BackrefEntryHit {
                face: face.to_string(),
                branch: branch.to_string(),
                default_branch,
                position: position as i64,
                module_id,
                latest,
                presented_language: entry.language.clone(),
                version_ids,
                page_languages: page_languages.into_iter().collect(),
            });
        }
    }
    Ok(hits)
}

impl crate::store::Store {
    /// Reverse references for one page entity: every
    /// version, assembly, index face, showroom row,
    /// product and share presenting it, with counts — the
    /// impact-analysis base (line C1). Pure read over this
    /// store's database; see the module docs for the
    /// caliber of each layer and the local-vs-server scope
    /// of the share layer.
    pub fn page_backrefs(&self, page_id: &str) -> Result<PageBackrefs, String> {
        let conn = &self.conn;
        let base_languages = self.base_lang_order();
        let mut report = PageBackrefs {
            page_id: page_id.to_string(),
            exists: false,
            counts: PageBackrefCounts::default(),
            versions: Vec::new(),
            assemblies: Vec::new(),
            indexes: Vec::new(),
            showroom: Vec::new(),
            products: Vec::new(),
            shares: BackrefShares::default(),
            legacy_showroom: 0,
            legacy_product_materials: 0,
            legacy_shares: 0,
            unavailable_layers: Vec::new(),
            layer_errors: Vec::new(),
        };
        let db = |e: rusqlite::Error| e.to_string();
        report.exists = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
                params![page_id],
                |r| r.get(0),
            )
            .map_err(db)?;
        if !report.exists {
            return Ok(report);
        }

        // ---- layer 1: module versions ----
        let mut version_languages: HashMap<String, BTreeSet<String>> = HashMap::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT r.id, r.position, r.provenance, lc.language,
                            v.id, v.module_id, v.kind, v.number, v.name,
                            t.trashed_ms, m.name,
                            mt.module_id IS NOT NULL, c.version_id IS NOT NULL
                     FROM module_page_references r
                     JOIN module_page_groups g ON g.id=r.group_id
                     JOIN module_language_contents lc ON lc.id=g.language_content_id
                     JOIN module_versions v ON v.id=lc.version_id
                     JOIN modules m ON m.id=v.module_id
                     LEFT JOIN module_version_trash t ON t.version_id=v.id
                     LEFT JOIN module_trash mt ON mt.module_id=v.module_id
                     LEFT JOIN module_version_consumptions c ON c.version_id=v.id
                     WHERE r.page_id=?1
                     ORDER BY m.name, v.created_ms, v.id, lc.language, r.position",
                )
                .map_err(db)?;
            let rows = stmt
                .query_map(params![page_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, Option<i64>>(9)?,
                        r.get::<_, String>(10)?,
                        r.get::<_, bool>(11)?,
                        r.get::<_, bool>(12)?,
                    ))
                })
                .map_err(db)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db)?;
            drop(stmt);
            let mut seat: HashMap<String, usize> = HashMap::new();
            for row in rows {
                let (reference_id, position, provenance, language, version_id, module_id, kind, number, name, trashed_ms, module_name, module_trashed, consumed) = row;
                version_languages
                    .entry(version_id.clone())
                    .or_default()
                    .insert(language.clone());
                let index = match seat.get(&version_id) {
                    Some(&index) => index,
                    None => {
                        report.versions.push(BackrefVersion {
                            module_id,
                            module_name,
                            version_id: version_id.clone(),
                            kind: if kind == "draft" {
                                VersionKind::Draft
                            } else {
                                VersionKind::Formal
                            },
                            number,
                            name,
                            trashed: trashed_ms.is_some(),
                            module_trashed,
                            consumed,
                            languages: Vec::new(),
                            references: Vec::new(),
                        });
                        let index = report.versions.len() - 1;
                        seat.insert(version_id, index);
                        index
                    }
                };
                report.versions[index].references.push(BackrefReference {
                    reference_id,
                    language,
                    position,
                    provenance,
                });
            }
            for version in &mut report.versions {
                if let Some(languages) = version_languages.get(&version.version_id) {
                    version.languages = languages.iter().cloned().collect();
                }
            }
        }

        // ---- layer 2: assemblies ----
        {
            let mut stmt = conn
                .prepare(
                    "SELECT a.id, a.name, p.position
                     FROM module_assembly_pages p
                     JOIN module_assemblies a ON a.id=p.assembly_id
                     WHERE p.page_id=?1
                     ORDER BY a.name, a.id, p.position",
                )
                .map_err(db)?;
            let rows = stmt
                .query_map(params![page_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })
                .map_err(db)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db)?;
            drop(stmt);
            let mut seat: HashMap<String, usize> = HashMap::new();
            for (assembly_id, name, position) in rows {
                let index = match seat.get(&assembly_id) {
                    Some(&index) => index,
                    None => {
                        report.assemblies.push(BackrefAssembly {
                            assembly_id: assembly_id.clone(),
                            name,
                            positions: Vec::new(),
                        });
                        let index = report.assemblies.len() - 1;
                        seat.insert(assembly_id, index);
                        index
                    }
                };
                report.assemblies[index].positions.push(position);
            }
        }

        let mut latest_cache: HashMap<String, Vec<String>> = HashMap::new();
        // Source-object hit sets the share layer matches on:
        // a share presents its source's standing face — an
        // index share the default branch head, a showroom
        // share the showroom deck, a product share the
        // product's materials.
        let mut index_share_hits: HashSet<String> = HashSet::new();
        let mut showroom_share_hits: HashSet<String> = HashSet::new();
        let mut product_share_hits: HashSet<String> = HashSet::new();

        // ---- layer 3: indexes (working + published) ----
        for index in list_indexes(conn).map_err(db)? {
            let mut hits: Vec<BackrefEntryHit> = Vec::new();
            match list_index_branches(conn, &index.id) {
                Ok(branches) => {
                    let default_branch = branches
                        .iter()
                        .find(|(name, _)| name == "main")
                        .or_else(|| branches.first())
                        .map(|(name, _)| name.clone());
                    for (branch, head) in &branches {
                        let Some(head) = head else { continue };
                        let is_default = default_branch.as_deref() == Some(branch.as_str());
                        match read_index_entries_resolved_for_language(
                            conn,
                            head,
                            None,
                            &base_languages,
                        )
                        .and_then(|entries| {
                            entry_hits(
                                conn,
                                &entries,
                                "working",
                                branch,
                                is_default,
                                true,
                                &base_languages,
                                &version_languages,
                                &mut latest_cache,
                            )
                        }) {
                            Ok(mut found) => {
                                if is_default && !found.is_empty() {
                                    index_share_hits.insert(index.id.clone());
                                }
                                hits.append(&mut found);
                            }
                            Err(e) => report.layer_errors.push(format!(
                                "index {} branch {}: {e}",
                                index.id, branch
                            )),
                        }
                    }
                }
                Err(e) => report
                    .layer_errors
                    .push(format!("index {} branches: {e}", index.id)),
            }
            match list_index_pins(conn, &index.id) {
                Ok(Some(_)) => {
                    match read_index_pins_resolved_for_language(
                        conn,
                        &index.id,
                        None,
                        &base_languages,
                    )
                    .and_then(|entries| {
                        entry_hits(
                            conn,
                            &entries,
                            "published",
                            "",
                            false,
                            false,
                            &base_languages,
                            &version_languages,
                            &mut latest_cache,
                        )
                    }) {
                        Ok(mut found) => hits.append(&mut found),
                        Err(e) => report
                            .layer_errors
                            .push(format!("index {} pins: {e}", index.id)),
                    }
                }
                Ok(None) => {}
                Err(e) => report
                    .layer_errors
                    .push(format!("index {} pins: {e}", index.id)),
            }
            if !hits.is_empty() {
                report.indexes.push(BackrefIndex {
                    index_id: index.id,
                    index_name: index.name,
                    hits,
                });
            }
        }

        // ---- layer 4: showroom （演示） ----
        if table_exists(conn, "showroom").map_err(db)? {
            report.legacy_showroom = conn
                .query_row(
                    "SELECT COUNT(*) FROM showroom
                     WHERE canon_index_id IS NULL OR canon_index_id=''",
                    [],
                    |r| r.get(0),
                )
                .map_err(db)?;
            let trashed = trashed_object_ids(conn, "showroom").map_err(db)?;
            let mut stmt = conn
                .prepare(
                    "SELECT id, title, state, scope, canon_index_id, canon_commit_id
                     FROM showroom
                     WHERE canon_index_id IS NOT NULL AND canon_index_id<>''
                     ORDER BY created_ms DESC, id",
                )
                .map_err(db)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                    ))
                })
                .map_err(db)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db)?;
            drop(stmt);
            for (showroom_id, title, state, scope, canon_index_id, canon_commit_id) in rows {
                // The standing presentation caliber
                // (`read_showroom_canon_entries`): pin board
                // first (frozen identities), anchored
                // commit second (latest follows at read).
                let presented = match list_index_pins(conn, &canon_index_id) {
                    Ok(Some(_)) => read_index_pins_resolved_for_language(
                        conn,
                        &canon_index_id,
                        None,
                        &base_languages,
                    )
                    .map(|entries| (entries, false)),
                    Ok(None) => match &canon_commit_id {
                        Some(commit_id) => read_index_entries_resolved_for_language(
                            conn,
                            commit_id,
                            None,
                            &base_languages,
                        )
                        .map(|entries| (entries, true)),
                        None => Ok((Vec::new(), false)),
                    },
                    Err(e) => Err(e),
                };
                let hits = match presented.and_then(|(entries, expand_latest)| {
                    entry_hits(
                        conn,
                        &entries,
                        "showroom",
                        "",
                        false,
                        expand_latest,
                        &base_languages,
                        &version_languages,
                        &mut latest_cache,
                    )
                }) {
                    Ok(hits) => hits,
                    Err(e) => {
                        report
                            .layer_errors
                            .push(format!("showroom {showroom_id}: {e}"));
                        Vec::new()
                    }
                };
                if !hits.is_empty() {
                    showroom_share_hits.insert(showroom_id.clone());
                    report.showroom.push(BackrefShowroom {
                        trashed: trashed.contains(&showroom_id),
                        showroom_id,
                        title,
                        state,
                        scope,
                        canon_index_id,
                        hits,
                    });
                }
            }
        } else {
            report.unavailable_layers.push("showroom".to_string());
        }

        // ---- layer 5: products ----
        if table_exists(conn, "products").map_err(db)?
            && table_exists(conn, "product_materials").map_err(db)?
        {
            report.legacy_product_materials = conn
                .query_row(
                    "SELECT COUNT(*) FROM product_materials
                     WHERE ref_kind IN ('deck','index')",
                    [],
                    |r| r.get(0),
                )
                .map_err(db)?;
            let trashed = trashed_object_ids(conn, "product").map_err(db)?;
            let mut stmt = conn
                .prepare(
                    "SELECT p.id, p.name, p.status, p.origin,
                            m.id, m.title, m.ref_kind, m.ref_id
                     FROM products p
                     JOIN product_materials m ON m.product_id=p.id
                     WHERE m.ref_kind IN ('module_index','module_version','showroom')
                     ORDER BY p.name, p.id, m.sort, m.created_ms, m.id",
                )
                .map_err(db)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                    ))
                })
                .map_err(db)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db)?;
            drop(stmt);
            let mut seat: HashMap<String, usize> = HashMap::new();
            for (product_id, product_name, status, origin, material_id, title, ref_kind, ref_id) in rows
            {
                let hits = match ref_kind.as_str() {
                    "module_index" => match get_index_branch_head(conn, &ref_id, "main") {
                        Ok(Some(head)) => read_index_entries_resolved_for_language(
                            conn,
                            &head,
                            None,
                            &base_languages,
                        )
                        .and_then(|entries| {
                            entry_hits(
                                conn,
                                &entries,
                                "product",
                                "main",
                                true,
                                true,
                                &base_languages,
                                &version_languages,
                                &mut latest_cache,
                            )
                        }),
                        Ok(None) => Ok(Vec::new()),
                        Err(e) => Err(e),
                    },
                    "showroom" => {
                        // A published-demo material (line
                        // C-demo) presents exactly what the
                        // showroom row presents: pin board
                        // first, anchored commit second —
                        // the layer-4 caliber, reached
                        // through the material's ref.
                        let anchor: Option<(Option<String>, Option<String>)> = conn
                            .query_row(
                                "SELECT canon_index_id, canon_commit_id
                                 FROM showroom WHERE id=?1",
                                params![ref_id],
                                |r| {
                                    Ok((
                                        r.get::<_, Option<String>>(0)?,
                                        r.get::<_, Option<String>>(1)?,
                                    ))
                                },
                            )
                            .optional()
                            .map_err(|e| e)?;
                        match anchor {
                            Some((Some(canon_index_id), canon_commit_id))
                                if !canon_index_id.is_empty() =>
                            {
                                let presented =
                                    match list_index_pins(conn, &canon_index_id) {
                                        Ok(Some(_)) => {
                                            read_index_pins_resolved_for_language(
                                                conn,
                                                &canon_index_id,
                                                None,
                                                &base_languages,
                                            )
                                            .map(|entries| (entries, false))
                                        }
                                        Ok(None) => match &canon_commit_id {
                                            Some(commit_id) => {
                                                read_index_entries_resolved_for_language(
                                                    conn,
                                                    commit_id,
                                                    None,
                                                    &base_languages,
                                                )
                                                .map(|entries| (entries, true))
                                            }
                                            None => Ok((Vec::new(), false)),
                                        },
                                        Err(e) => Err(e),
                                    };
                                presented.and_then(|(entries, expand_latest)| {
                                    entry_hits(
                                        conn,
                                        &entries,
                                        "product",
                                        "",
                                        false,
                                        expand_latest,
                                        &base_languages,
                                        &version_languages,
                                        &mut latest_cache,
                                    )
                                })
                            }
                            _ => Ok(Vec::new()),
                        }
                    }
                    _ => match get_resolved_version(conn, &ref_id) {
                        Ok(Some(version)) => {
                            let entry = ModuleIndexEntry {
                                version_id: version.id.clone(),
                                language: resolve_language(
                                    conn,
                                    &version.id,
                                    "",
                                    &base_languages,
                                )
                                .ok()
                                .flatten()
                                .map(|content| content.language)
                                .unwrap_or_default(),
                                policy_json: String::new(),
                                entry_json: String::new(),
                            };
                            entry_hits(
                                conn,
                                &[entry],
                                "product",
                                "",
                                false,
                                false,
                                &base_languages,
                                &version_languages,
                                &mut latest_cache,
                            )
                        }
                        Ok(None) => Ok(Vec::new()),
                        Err(e) => Err(e),
                    },
                };
                let hits = match hits {
                    Ok(hits) => hits,
                    Err(e) => {
                        report
                            .layer_errors
                            .push(format!("product material {material_id}: {e}"));
                        Vec::new()
                    }
                };
                if hits.is_empty() {
                    continue;
                }
                product_share_hits.insert(product_id.clone());
                let index = match seat.get(&product_id) {
                    Some(&index) => index,
                    None => {
                        report.products.push(BackrefProduct {
                            trashed: trashed.contains(&product_id),
                            product_id: product_id.clone(),
                            product_name,
                            status,
                            origin,
                            materials: Vec::new(),
                        });
                        let index = report.products.len() - 1;
                        seat.insert(product_id, index);
                        index
                    }
                };
                report.products[index].materials.push(BackrefProductMaterial {
                    material_id,
                    title,
                    ref_kind,
                    ref_id,
                    hits,
                });
            }
        } else {
            report.unavailable_layers.push("products".to_string());
        }

        // ---- layer 6: shares ----
        if table_exists(conn, "shares").map_err(db)? {
            let now = crate::auth::now_ms();
            let source_hits = |kind: &str, id: &str| match kind {
                "module_index" => index_share_hits.contains(id),
                "showroom" => showroom_share_hits.contains(id),
                "product" => product_share_hits.contains(id),
                _ => false,
            };
            report.legacy_shares = conn
                .query_row(
                    "SELECT COUNT(*) FROM shares
                     WHERE item_kind NOT IN ('module_index','showroom','product')",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .map_err(db)?;
            if table_exists(conn, "link_shares").map_err(db)? {
                report.legacy_shares += conn
                    .query_row(
                        "SELECT COUNT(*) FROM link_shares
                         WHERE source_kind NOT IN ('module_index','showroom','product')",
                        [],
                        |r| r.get::<_, i64>(0),
                    )
                    .map_err(db)?;
            }
            let mut stmt = conn
                .prepare(
                    "SELECT id, item_kind, item_id, title, from_user,
                            target_kind, target_id, expires_ms
                     FROM shares
                     WHERE item_kind IN ('module_index','showroom','product')
                     ORDER BY created_ms DESC, id",
                )
                .map_err(db)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, i64>(7)?,
                    ))
                })
                .map_err(db)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db)?;
            drop(stmt);
            let mut recipients: BTreeSet<String> = BTreeSet::new();
            for (share_id, item_kind, item_id, title, from_user, target_kind, target_id, expires_ms) in rows
            {
                if !source_hits(&item_kind, &item_id) {
                    continue;
                }
                let expired = expires_ms > 0 && expires_ms <= now;
                let share_recipients = if expired {
                    Vec::new()
                } else {
                    // The standing expansion, verbatim: the
                    // same set a follow-latest update fans
                    // out to.
                    let share = serde_json::json!({
                        "id": share_id,
                        "from_user": from_user,
                        "target_kind": target_kind,
                        "target_id": target_id,
                    });
                    match self.share_recipients(&share) {
                        Ok(mut found) => {
                            found.sort();
                            found
                        }
                        Err(e) => {
                            report
                                .layer_errors
                                .push(format!("share {share_id} recipients: {e}"));
                            Vec::new()
                        }
                    }
                };
                recipients.extend(share_recipients.iter().cloned());
                report.shares.shares.push(BackrefShare {
                    share_id,
                    item_kind,
                    item_id,
                    title,
                    from_user,
                    target_kind,
                    target_id,
                    expires_ms,
                    expired,
                    recipients: share_recipients,
                });
            }
            if table_exists(conn, "link_shares").map_err(db)? {
                let mut stmt = conn
                    .prepare(
                        "SELECT token_hash, title, from_user, source_kind, source_id, expires_ms
                         FROM link_shares
                         WHERE source_kind IN ('module_index','showroom','product')
                         ORDER BY created_ms DESC, token_hash",
                    )
                    .map_err(db)?;
                let rows = stmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, i64>(5)?,
                        ))
                    })
                    .map_err(db)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(db)?;
                drop(stmt);
                for (token_hash, title, from_user, source_kind, source_id, expires_ms) in rows {
                    if !source_hits(&source_kind, &source_id) {
                        continue;
                    }
                    let expired = expires_ms > 0 && expires_ms <= now;
                    let claimers = if expired
                        || !table_exists(conn, "link_share_claims").map_err(db)?
                    {
                        Vec::new()
                    } else {
                        let mut stmt = conn
                            .prepare(
                                "SELECT user_id FROM link_share_claims
                                 WHERE token_hash=?1 ORDER BY user_id",
                            )
                            .map_err(db)?;
                        let found = stmt
                            .query_map(params![token_hash], |r| r.get::<_, String>(0))
                            .map_err(db)?
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(db)?;
                        drop(stmt);
                        found
                            .into_iter()
                            .filter(|uid| !uid.is_empty() && uid != &from_user)
                            .collect()
                    };
                    recipients.extend(claimers.iter().cloned());
                    report.shares.link_shares.push(BackrefLinkShare {
                        title,
                        from_user,
                        source_kind,
                        source_id,
                        expires_ms,
                        expired,
                        recipients: claimers,
                    });
                }
            }
            report.shares.recipients = recipients.into_iter().collect();
        } else {
            report.unavailable_layers.push("shares".to_string());
        }

        // ---- counts, derived from the lists above ----
        let counts = &mut report.counts;
        counts.references = report
            .versions
            .iter()
            .map(|version| version.references.len() as i64)
            .sum();
        counts.versions = report.versions.len() as i64;
        counts.formal_versions = report
            .versions
            .iter()
            .filter(|version| version.kind == VersionKind::Formal)
            .count() as i64;
        counts.draft_versions = counts.versions - counts.formal_versions;
        counts.trashed_versions = report
            .versions
            .iter()
            .filter(|version| version.trashed)
            .count() as i64;
        counts.modules = report
            .versions
            .iter()
            .map(|version| version.module_id.as_str())
            .collect::<HashSet<_>>()
            .len() as i64;
        counts.assemblies = report.assemblies.len() as i64;
        counts.indexes = report
            .indexes
            .iter()
            .filter(|index| index.hits.iter().any(|hit| hit.face == "working"))
            .count() as i64;
        counts.default_branch_indexes = report
            .indexes
            .iter()
            .filter(|index| {
                index
                    .hits
                    .iter()
                    .any(|hit| hit.face == "working" && hit.default_branch)
            })
            .count() as i64;
        counts.published_indexes = report
            .indexes
            .iter()
            .filter(|index| index.hits.iter().any(|hit| hit.face == "published"))
            .count() as i64;
        counts.showroom = report.showroom.len() as i64;
        counts.live_showroom = report
            .showroom
            .iter()
            .filter(|row| row.state == "live" && !row.trashed)
            .count() as i64;
        counts.products = report.products.len() as i64;
        counts.shares = report.shares.shares.len() as i64;
        counts.link_shares = report.shares.link_shares.len() as i64;
        counts.share_recipients = report.shares.recipients.len() as i64;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn temp_store(tag: &str) -> (Store, std::path::PathBuf) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-backrefs-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        (store, root)
    }

    fn formal_version(store: &mut Store, module_id: &str, language: &str) -> String {
        let draft = store
            .create_module_version(module_id, VersionKind::Draft, None)
            .unwrap();
        store
            .append_module_page(&draft.id, language, "hash-seed", "seed", "")
            .unwrap();
        store
            .formalize_module_version(&draft.id, crate::semver::Increment::Minor)
            .unwrap()
            .id
    }

    #[test]
    fn page_backrefs_walks_every_layer() {
        let (mut store, root) = temp_store("walk");
        // Module A: formal V1 (zh) holds the shared page;
        // module B: a draft references the same entity.
        let module_a = store.create_module_record("A", "").unwrap();
        let version_a = formal_version(&mut store, &module_a.id, "zh");
        let page = store
            .append_module_page(&version_a, "zh", "hash-shared", "shared", "")
            .unwrap();
        let module_b = store.create_module_record("B", "").unwrap();
        let draft_b = store
            .create_module_version(&module_b.id, VersionKind::Draft, None)
            .unwrap();
        store
            .reference_module_page(&draft_b.id, "en", &page.id)
            .unwrap();
        // An unrelated page must not leak into the report.
        let other = store
            .append_module_page(&version_a, "zh", "hash-other", "other", "")
            .unwrap();

        // Index following module A latest, pinned to the
        // board; a showroom row anchored on it; a product
        // material naming the index; a share of the index
        // to one user plus one claimer.
        let index_id = store.create_module_index("idx").unwrap();
        let entry = ModuleIndexEntry {
            version_id: version_a.clone(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"latest\"}".to_string(),
            entry_json: serde_json::json!({
                "entry_id": "e1",
                "module_id": module_a.id,
                "version_id": version_a,
            })
            .to_string(),
        };
        let commit = store
            .commit_module_index_entries(&index_id, "main", "tester", "init", &[entry])
            .unwrap();
        store.set_module_index_pins(&index_id, &commit).unwrap();
        store
            .conn
            .execute_batch(&format!(
                "INSERT INTO showroom(id,title,submitted_by,state,created_ms,scope,canon_index_id,canon_commit_id)
                 VALUES('show-1','演示一','alice','live',1,'org_public','{index_id}','{}');
                 INSERT INTO products(id,name,origin,owner_id,created_ms,status)
                 VALUES('prod-1','产品一','personal','alice',1,'on');
                 INSERT INTO product_materials(id,product_id,kind,title,ref_kind,ref_id,created_ms)
                 VALUES('mat-1','prod-1','ppt','材料','module_index','{index_id}',1);
                 INSERT INTO product_materials(id,product_id,kind,title,ref_kind,ref_id,created_ms)
                 VALUES('mat-2','prod-1','ppt','演示材料','showroom','show-1',1);
                 INSERT INTO shares(id,item_kind,item_id,title,from_user,target_kind,target_id,created_ms)
                 VALUES('share-1','module_index','{index_id}','分享','alice','user','bob',1);
                 INSERT INTO share_claims(share_id,user_id,claimed_ms)
                 VALUES('share-1','carol',1);
                 INSERT INTO link_shares(token_hash,title,from_user,file_hash,created_ms,source_kind,source_id)
                 VALUES('tok-1','链接','alice','hash',1,'product','prod-1');
                 INSERT INTO link_share_claims(token_hash,user_id,claimed_ms)
                 VALUES('tok-1','dave',1);",
                commit
            ))
            .unwrap();
        let assembly = store.create_module_assembly("拼装", &[page.id.clone()]).unwrap();

        let report = store.page_backrefs(&page.id).unwrap();
        assert!(report.exists);
        assert_eq!(report.counts.references, 2);
        assert_eq!(report.counts.versions, 2);
        assert_eq!(report.counts.formal_versions, 1);
        assert_eq!(report.counts.draft_versions, 1);
        assert_eq!(report.counts.modules, 2);
        assert_eq!(report.counts.assemblies, 1);
        assert_eq!(report.assemblies[0].assembly_id, assembly.id);
        assert_eq!(report.counts.indexes, 1);
        assert_eq!(report.counts.default_branch_indexes, 1);
        assert_eq!(report.counts.published_indexes, 1);
        let working = report.indexes[0]
            .hits
            .iter()
            .find(|hit| hit.face == "working")
            .unwrap();
        assert!(working.latest);
        assert_eq!(working.version_ids, vec![version_a.clone()]);
        assert_eq!(working.page_languages, vec!["zh".to_string()]);
        assert_eq!(report.counts.showroom, 1);
        assert_eq!(report.counts.live_showroom, 1);
        assert_eq!(report.counts.products, 1);
        // Both material forms present the page: the index
        // material and the published-demo (showroom)
        // material beside it.
        assert_eq!(report.products[0].materials.len(), 2);
        assert_eq!(report.counts.shares, 1);
        assert_eq!(report.counts.link_shares, 1);
        // bob (target) + carol (claimer) + dave (link claimer).
        assert_eq!(report.counts.share_recipients, 3);
        assert_eq!(
            report.shares.recipients,
            vec!["bob".to_string(), "carol".to_string(), "dave".to_string()]
        );
        assert!(report.unavailable_layers.is_empty());
        assert!(report.layer_errors.is_empty());

        // The unrelated page is referenced once, by the
        // formal version only — no index/showroom/product/
        // share layer presents it... except the index entry
        // resolves to version_a, which also holds `other`.
        // That is the honest answer: editing `other`
        // touches the same presented version.
        let other_report = store.page_backrefs(&other.id).unwrap();
        assert_eq!(other_report.counts.references, 1);
        assert_eq!(other_report.counts.indexes, 1);

        // A missing entity is a fact, not an error.
        let missing = store.page_backrefs("no-such-page").unwrap();
        assert!(!missing.exists);
        assert_eq!(missing.counts.references, 0);

        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn latest_entry_hits_through_a_non_base_language() {
        // Module A: V1 carries en + the shared page, V2
        // (newer) carries zh only. A follow-latest entry
        // presents V2 to zh readers and V1 to en readers;
        // the base-order resolution alone would miss it.
        let (mut store, root) = temp_store("latest-lang");
        let module_a = store.create_module_record("A", "").unwrap();
        let version_en = formal_version(&mut store, &module_a.id, "en");
        let page = store
            .append_module_page(&version_en, "en", "hash-shared", "shared", "")
            .unwrap();
        let _version_zh = formal_version(&mut store, &module_a.id, "zh");
        let index_id = store.create_module_index("idx").unwrap();
        let entry = ModuleIndexEntry {
            version_id: version_en.clone(),
            language: "en".to_string(),
            policy_json: "{\"mode\":\"latest\"}".to_string(),
            entry_json: serde_json::json!({
                "entry_id": "e1",
                "module_id": module_a.id,
                "version_id": version_en,
            })
            .to_string(),
        };
        store
            .commit_module_index_entries(&index_id, "main", "tester", "init", &[entry])
            .unwrap();
        let report = store.page_backrefs(&page.id).unwrap();
        assert_eq!(report.counts.indexes, 1);
        let hit = &report.indexes[0].hits[0];
        assert!(hit.latest);
        assert_eq!(hit.version_ids, vec![version_en]);
        assert_eq!(hit.page_languages, vec!["en".to_string()]);
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }
}
