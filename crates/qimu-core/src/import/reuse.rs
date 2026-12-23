//! Match an entire group with multiplicity, recording any permutation. A page inside a longer version is not a standalone module.
//!
//! A per-page import may reuse a complete version across source sections.
//! Explicit multi-page blocks remain independent. A partial match shares
//! the page entity without importing unrelated pages from its version.
use super::*;
use crate::module_model as model;

pub(super) struct Existing {
    pub module: model::Module,
    pub version: model::ModuleVersion,
    pub language: String,
    pub pages: Vec<model::Page>,
    pub order: Vec<usize>,
    pub single_page: Option<model::SinglePageRef>,
}

fn longest(
    conn: &Connection,
    root: &std::path::Path,
    opened: &ModuleImportOpened,
    facts: &[(usize, String)],
    indices: &[usize],
    target: Option<&str>,
    allow_single: bool,
    probed: &mut std::collections::HashMap<String, bool>,
) -> rusqlite::Result<Option<Existing>> {
    // A recorded content hash is not the bytes: a candidate
    // whose blob no longer stands locally must not be
    // reused, or the import lands a reference to absent
    // content and reports success. Probing here sends the
    // block down the fresh-landing road instead, whose
    // split re-stores the fragment from the source deck.
    // Verdicts cache per hash across the whole plan --
    // candidates share pages, and cursors revisit them.
    let mut blob_present = |hash: &str| -> bool {
        if hash.is_empty() { return false; }
        *probed.entry(hash.to_string())
            .or_insert_with(|| crate::store_files::blob_present_locally(conn, root, hash))
    };
    let first = indices[0];
    let language = &facts[first].1;
    let fp = &opened.pages[first].fingerprint;
    if fp.is_empty() { return Ok(None); }
    let mut stmt = conn.prepare(
        "SELECT DISTINCT v.id,v.module_id,v.created_ms FROM module_page_contents c
         JOIN module_page_references r ON r.page_id=c.page_id
         JOIN module_page_groups g ON g.id=r.group_id
         JOIN module_language_contents l ON l.id=g.language_content_id
         JOIN module_versions v ON v.id=l.version_id
         WHERE c.fingerprint=?1 AND l.language=?2 AND v.kind='formal'
           AND (?3 IS NULL OR v.module_id=?3)
           AND NOT EXISTS (SELECT 1 FROM module_trash t WHERE t.module_id=v.module_id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=v.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions t WHERE t.version_id=v.id)
         ORDER BY v.created_ms DESC,v.id"
    )?;
    let rows = stmt.query_map(rusqlite::params![fp, language, target], |row|
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    let mut best: Option<Existing> = None;
    let mut fallback = None;
    for row in rows {
        let (vid, mid) = row?;
        let pages = model::list_pages(conn, &vid, language)?;
        let count = pages.len();
        // Keep the newest matching occurrence in reserve. Even a one-page
        // complete version takes precedence over a partial match.
        if allow_single && count > 1 && fallback.is_none() && best.is_none() {
            if let Some((slot, page)) = pages.iter().enumerate()
                .find(|(_, p)| p.fingerprint == *fp && blob_present(&p.content_hash))
            {
                if let (Some(module), Some(version)) =
                    (model::get_module(conn, &mid)?, model::get_version(conn, &vid)?)
                {
                    fallback = Some(Existing {
                        module, version, language: language.clone(),
                        single_page: Some(model::SinglePageRef::from_page(page, slot)),
                        pages: vec![page.clone()], order: Vec::new(),
                    });
                }
            }
        }
        if count == 0 || count > indices.len()
            || best.as_ref().is_some_and(|b| b.pages.len() > count
                || (b.pages.len() == count && b.order.is_empty()))
            || pages.iter().any(|p| p.fingerprint.is_empty() || !blob_present(&p.content_hash))
        { continue; }
        // Consume each occurrence once. A/A/B cannot match A/B/B.
        let mut slots = std::collections::HashMap::<&str, std::collections::VecDeque<usize>>::new();
        for (slot, page) in pages.iter().enumerate() {
            slots.entry(&page.fingerprint).or_default().push_back(slot);
        }
        let mut order = Vec::with_capacity(count);
        for &i in &indices[..count] {
            if facts[i].1 != *language { break; }
            let Some(slot) = slots.get_mut(opened.pages[i].fingerprint.as_str())
                .and_then(|queue| queue.pop_front()) else { break };
            order.push(slot);
        }
        if order.len() != count { continue; }
        if order.iter().copied().eq(0..count) { order.clear(); }
        // For equally long matches prefer a native-order version, then
        // the most recently created formal version from the SQL ordering.
        if !order.is_empty() && best.as_ref().is_some_and(|b| b.pages.len() == count) {
            continue;
        }
        // A candidate whose module/version row vanished
        // under the match is skipped, never fatal to the
        // whole import: the next candidate -- or a fresh
        // split -- still lands the pages.
        let (Ok(Some(module)), Ok(Some(version))) =
            (model::get_module(conn, &mid), model::get_version(conn, &vid))
        else { continue };
        best = Some(Existing {
            module,
            version,
            language: language.clone(),
            order,
            single_page: None,
            pages,
        });
        if best.as_ref().is_some_and(|b| b.pages.len() == indices.len() && b.order.is_empty()) { break; }
    }
    Ok(best.or(fallback))
}

pub(super) fn plan(
    conn: &Connection,
    root: &std::path::Path,
    opened: &ModuleImportOpened,
    blocks: &[ImportBlockSpec],
    facts: &[(usize, String)],
    target: Option<&str>,
) -> Result<Vec<(ImportBlockSpec, Option<Existing>)>, String> {
    let mut out = Vec::new();
    let mut probed = std::collections::HashMap::<String, bool>::new();
    // A native section is presentation metadata, not a reuse boundary.
    // Only consume adjacent positions that cover the complete version.
    if target.is_none()
        && blocks.iter().all(|b| b.pages.len() == 1 && b.lang.is_none())
    {
        let order: Vec<_> = blocks.iter().map(|b| b.pages[0]).collect();
        let mut cursor = 0;
        while cursor < order.len() {
            let hit = longest(conn, root, opened, facts, &order[cursor..], None, true, &mut probed)
                .map_err(|e| e.to_string())?;
            let end = cursor + hit.as_ref().map_or(1, |h| h.pages.len());
            let mut block = blocks[cursor].clone();
            block.pages = order[cursor..end].to_vec();
            out.push((block, hit));
            cursor = end;
        }
        return Ok(out);
    }
    for block in blocks {
        let mut start = 0;
        let mut cursor = 0;
        while cursor < block.pages.len() {
            let hit = longest(conn, root, opened, facts, &block.pages[cursor..], target, false, &mut probed)
                .map_err(|e| e.to_string())?;
            // Explicit destination modules and hand-edited sections are
            // indivisible. A permutation belongs only to the resulting index.
            // Indivisible is also the chapter rule's other face: with
            // sections (or several blocks) a hit must cover the WHOLE
            // block, so an existing version spanning two chapters --
            // longer than either block -- matches neither and each
            // chapter lands on its own, page entities deduplicated
            // underneath.
            let whole_only = target.is_some() || opened.sections.is_some() || blocks.len() > 1;
            if let Some(hit) = hit.filter(|h| !whole_only || h.pages.len() == block.pages.len()) {
                if start < cursor {
                    out.push((ImportBlockSpec { pages: block.pages[start..cursor].to_vec(), ..block.clone() }, None));
                }
                let end = cursor + hit.pages.len();
                out.push((ImportBlockSpec { pages: block.pages[cursor..end].to_vec(), ..block.clone() }, Some(hit)));
                start = end;
                cursor = end;
            } else if whole_only {
                break;
            } else {
                cursor += 1;
            }
        }
        if start < block.pages.len() {
            out.push((ImportBlockSpec { pages: block.pages[start..].to_vec(), ..block.clone() }, None));
        }
    }
    Ok(out)
}

pub(super) fn check_pending(
    conn: &Connection,
    rec: &model::ModulePendingImport,
    ordinal: usize,
    block: &model::ModulePendingImportBlock,
) -> Result<(), String> {
    let language = block.first_language.as_deref().ok_or("复用版本缺少语言")?;
    let version = model::get_resolved_version(conn, &block.version_id)
        .map_err(|e| e.to_string())?.ok_or("复用版本已被删除，请重新导入")?;
    let mut pages = model::list_pages(conn, &version.id, language).map_err(|e| e.to_string())?;
    if let Some(selected) = &block.single_page {
        pages.retain(|p| selected.matches(p));
    }
    let mut expected: Vec<_> = rec.pages.iter()
        .filter(|p| p.block_ordinal == ordinal as i64).collect();
    expected.sort_by_key(|p| p.target_position);
    if version.id != block.version_id || version.module_id != block.module_id
        || version.kind != model::VersionKind::Formal || pages.len() != expected.len()
        || !pages.iter().zip(expected).all(|(a, b)| a.id == b.page_id && a.fingerprint == b.fingerprint)
    {
        return Err("导入期间复用的页面或顺序发生变化，请重新导入".into());
    }
    Ok(())
}

/// A legacy hash is only a candidate. Recompute both sides from their
/// packages before promoting the cached key. Do not change page bytes,
/// identities, notes, revisions or any existing reference.
pub(super) fn upgrade_keys(
    store: &Store, package: &Package, slides: &[pptx::SlideRef],
    opened: &ModuleImportOpened,
) -> Result<(), String> {
    let mut upgrades = Vec::new();
    for (slide, plan) in slides.iter().zip(&opened.pages) {
        if plan.known_page_id.is_some() { continue; }
        let old = pptx::legacy_page_fingerprint(package, &slide.part);
        if old == slide.fingerprint { continue; }
        let Some(id) = model::find_page_id_by_fingerprint(&store.conn, &old)
            .map_err(|e| e.to_string())? else { continue };
        let Some(hash) = model::page_content_hash(&store.conn, &id)
            .map_err(|e| e.to_string())? else { continue };
        let Ok(bytes) = store.file_get(&hash) else { continue };
        let Ok(single) = Package::load(&bytes) else { continue };
        let Ok(parts) = pptx::slide_parts(&single) else { continue };
        if parts.len() == 1 && pptx::page_fingerprint(&single, &parts[0].0) == slide.fingerprint {
            upgrades.push((id, hash, old, &slide.fingerprint));
        }
    }
    if upgrades.is_empty() { return Ok(()); }
    let tx = store.conn.unchecked_transaction().map_err(|e| e.to_string())?;
    for (id, hash, old, current) in upgrades {
        tx.execute("UPDATE module_page_contents SET fingerprint=?1
                    WHERE page_id=?2 AND content_hash=?3 AND fingerprint=?4",
            rusqlite::params![current, id, hash, old]).map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())
}

pub(super) fn existing_fragment(
    store: &Store, fingerprint: &str,
) -> Result<Option<(String, String, String)>, String> {
    let Some(id) = model::find_page_id_by_fingerprint(&store.conn, fingerprint)
        .map_err(|e| e.to_string())? else { return Ok(None) };
    let Some(hash) = model::page_content_hash(&store.conn, &id)
        .map_err(|e| e.to_string())? else { return Ok(None) };
    // file_reader only reads the recipe row: it succeeds
    // even when the blob itself is gone. Probe the local
    // bytes for real, so a missing fragment falls back to
    // splitting the source deck (self-healing re-store)
    // instead of landing a reference to absent content.
    if !store.file_available_locally(&hash) { return Ok(None); }
    let signals = store.conn.query_row(
        "SELECT text_fp,loose_fp FROM module_page_contents WHERE page_id=?1 AND content_hash=?2",
        rusqlite::params![id, hash], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    ).map_err(|e| e.to_string())?;
    Ok(Some((hash, signals.0, signals.1)))
}
