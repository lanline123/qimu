//! Optional cross-language page translation links (line C,
//! user order 2026-12-19; provenance: 我方新增 — no original
//! counterpart).
//!
//! The language system spec (2026-12-06) is explicit that
//! language groups are zero-bound: no page in one language
//! is required to correspond to any page in another, groups
//! need not hold equal page counts, and resolution never
//! walks a cross-language binding. This module does not
//! change any of that. A translation link is an OPTIONAL,
//! user-declared association between two page ENTITIES —
//! "this page is the translation of that one" — recorded
//! only when the user says so, and read by exactly one
//! consumer: the 「待更新」 (stale translation) reminder.
//! Language resolution, fallback, group order and every
//! other model rule ignore the table entirely.
//!
//! Shape of the association:
//! - Directed: source = the original page, target = its
//!   translation. The reverse pair is a separate link the
//!   user may also declare; neither implies the other.
//! - Many-to-many: one source may name several targets
//!   (split translations), one target may name several
//!   sources (merged translations), and a page with no
//!   links at all is a language-unique page — the standing
//!   zero-binding default, not an error state.
//! - Entities, not references: the link names page entity
//!   ids, so it survives reordering, regrouping and
//!   reference removal, exactly like the entity's own
//!   identity does (§2.2/§2.3). Deleting the entity itself
//!   (storage-layer reclamation) cascades the link away.
//!
//! The stale mark is DERIVED, never event-written: each
//! link stores the source page's content stamp as it stood
//! when the link was declared or last reviewed
//! (`source_stamp`), and the target reads stale exactly
//! while the source's current stamp differs. Every content
//! edit road — single-page replace, whole-deck editor
//! save, notes edit, media recompression, title/description
//! write — moves at least one stamp input, so no edit path
//! needs a marking hook and none can forget one. Editing
//! the TARGET never clears the mark (the translation may
//! still lag the source); only an explicit review
//! (`review_translation_link` /
//! `review_page_translation_links`) re-stamps the link.
//! If the source is edited back to the stamped content,
//! the mark clears on its own — the translation is, in
//! fact, current again.
//!
//! The mark is a pure reminder, in the review-mark family
//! (「机翻」/「需复核」): it gates no publish, no export,
//! no action anywhere, and it coexists with those marks —
//! a version can wear 机翻 while one of its pages wears
//! 待更新， each saying its own thing.

use super::*;
use sha2::{Digest, Sha256};

/// One declared translation association, with the display
/// facts the faces need: both pages' titles and whether
/// the target currently reads stale (the source moved
/// since the link was declared / last reviewed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageTranslationLink {
    pub id: String,
    pub source_page_id: String,
    pub target_page_id: String,
    pub source_title: String,
    pub target_title: String,
    /// True while the source page's current content stamp
    /// differs from the stamp this link last reviewed —
    /// the target page's 「待更新」 state.
    pub stale: bool,
    pub created_ms: i64,
    /// When a human last reviewed this link and cleared
    /// the stale state (0 = never; the declaration stamp
    /// stands).
    pub reviewed_ms: i64,
}

/// The content stamp of one page entity: a digest over
/// every recorded content fact an edit can move — the
/// entity row's content pointer, title and description,
/// and the canonical content record's notes. A record-less
/// entity stamps on its row alone. `None` when the entity
/// does not exist.
pub fn page_content_stamp(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<Option<String>> {
    let row: Option<(String, String, String, String)> = conn
        .query_row(
            "SELECT p.content_hash, p.title, p.description,
                    COALESCE(c.notes_text, '')
             FROM module_pages p
             LEFT JOIN module_page_contents c ON c.page_id = p.id
             WHERE p.id = ?1",
            params![page_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    Ok(row.map(|(hash, title, description, notes)| {
        let mut h = Sha256::new();
        for part in [&hash, &title, &description, &notes] {
            h.update(part.len().to_le_bytes());
            h.update(part.as_bytes());
        }
        format!("{:x}", h.finalize())
    }))
}

/// Declare `target_page_id` a translation of
/// `source_page_id`. Idempotent: declaring an existing
/// pair returns the standing link untouched (its review
/// stamp is NOT refreshed — re-declaring is not a review).
/// Both pages must exist and differ; a page is never its
/// own translation.
pub fn link_page_translation(
    conn: &Connection,
    source_page_id: &str,
    target_page_id: &str,
) -> rusqlite::Result<PageTranslationLink> {
    if source_page_id == target_page_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "页面不能与自身建立翻译关联".to_string(),
        ));
    }
    let stamp = page_content_stamp(conn, source_page_id)?.ok_or_else(|| {
        rusqlite::Error::InvalidParameterName("源页面不存在".to_string())
    })?;
    if page_content_stamp(conn, target_page_id)?.is_none() {
        return Err(rusqlite::Error::InvalidParameterName(
            "目标页面不存在".to_string(),
        ));
    }
    let id = crate::auth::new_id("tlink");
    conn.execute(
        "INSERT OR IGNORE INTO module_page_translation_links
             (id, source_page_id, target_page_id, source_stamp, created_ms, reviewed_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, 0)",
        params![
            id,
            source_page_id,
            target_page_id,
            stamp,
            crate::auth::now_ms()
        ],
    )?;
    translation_link_by_pair(conn, source_page_id, target_page_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Remove one declared association by its id. Returns
/// whether a row stood. Removing a link touches neither
/// page; the target simply stops being reminded.
pub fn unlink_page_translation(
    conn: &Connection,
    link_id: &str,
) -> rusqlite::Result<bool> {
    let changed = conn.execute(
        "DELETE FROM module_page_translation_links WHERE id = ?1",
        params![link_id],
    )?;
    Ok(changed > 0)
}

/// Every link touching one page, both directions, oldest
/// first. Direction is the caller's read of
/// source/target against the page it asked about.
pub fn list_page_translation_links(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<Vec<PageTranslationLink>> {
    let mut stmt = conn.prepare(
        "SELECT l.id, l.source_page_id, l.target_page_id,
                COALESCE(sp.title, ''), COALESCE(tp.title, ''),
                l.source_stamp, l.created_ms, l.reviewed_ms
         FROM module_page_translation_links l
         LEFT JOIN module_pages sp ON sp.id = l.source_page_id
         LEFT JOIN module_pages tp ON tp.id = l.target_page_id
         WHERE l.source_page_id = ?1 OR l.target_page_id = ?1
         ORDER BY l.created_ms, l.id",
    )?;
    let rows = stmt
        .query_map(params![page_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for (id, source, target, source_title, target_title, stamp, created, reviewed) in rows {
        let current = page_content_stamp(conn, &source)?;
        out.push(PageTranslationLink {
            id,
            source_page_id: source,
            target_page_id: target,
            source_title,
            target_title,
            stale: current.as_deref() != Some(stamp.as_str()),
            created_ms: created,
            reviewed_ms: reviewed,
        });
    }
    Ok(out)
}

/// One link by its id, stale state derived as in the list
/// read. `None` when no such link stands. The numeric
/// consistency check (line C) names its pair this way.
pub fn translation_link_by_id(
    conn: &Connection,
    link_id: &str,
) -> rusqlite::Result<Option<PageTranslationLink>> {
    let pair: Option<(String, String)> = conn
        .query_row(
            "SELECT source_page_id, target_page_id
             FROM module_page_translation_links WHERE id = ?1",
            params![link_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match pair {
        Some((source, target)) => translation_link_by_pair(conn, &source, &target),
        None => Ok(None),
    }
}

fn translation_link_by_pair(
    conn: &Connection,
    source_page_id: &str,
    target_page_id: &str,
) -> rusqlite::Result<Option<PageTranslationLink>> {
    Ok(list_page_translation_links(conn, source_page_id)?
        .into_iter()
        .find(|l| l.source_page_id == source_page_id && l.target_page_id == target_page_id))
}

/// Review one link: the human has checked the translation
/// against the source's current content, so the link
/// re-stamps to that content and the target's 「待更新」
/// clears until the source moves again. Returns the link
/// as it now stands, `None` when no such link (or its
/// source page is gone).
pub fn review_translation_link(
    conn: &Connection,
    link_id: &str,
) -> rusqlite::Result<Option<PageTranslationLink>> {
    let pair: Option<(String, String)> = conn
        .query_row(
            "SELECT source_page_id, target_page_id
             FROM module_page_translation_links WHERE id = ?1",
            params![link_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((source, target)) = pair else {
        return Ok(None);
    };
    let Some(stamp) = page_content_stamp(conn, &source)? else {
        return Ok(None);
    };
    conn.execute(
        "UPDATE module_page_translation_links
         SET source_stamp = ?2, reviewed_ms = ?3
         WHERE id = ?1",
        params![link_id, stamp, crate::auth::now_ms()],
    )?;
    translation_link_by_pair(conn, &source, &target)
}

/// Review every incoming link of one page at once — the
/// page card's 「标记已复核」 seat: all sources this page
/// translates from are accepted at their current content.
/// Returns how many links were re-stamped.
pub fn review_page_translation_links(
    conn: &Connection,
    target_page_id: &str,
) -> rusqlite::Result<usize> {
    let links = list_page_translation_links(conn, target_page_id)?;
    let mut reviewed = 0;
    for link in links.iter().filter(|l| l.target_page_id == target_page_id) {
        if review_translation_link(conn, &link.id)?.is_some() {
            reviewed += 1;
        }
    }
    Ok(reviewed)
}

/// The translation-link facts of a set of pages, for the
/// page-wall read: per page, how many links touch it
/// (either direction) and whether it currently wears
/// 「待更新」 (some incoming link's source has moved).
/// Pages with no links are absent from the result — the
/// language-unique default needs no row.
pub fn page_translation_facts(
    conn: &Connection,
    page_ids: &[String],
) -> rusqlite::Result<std::collections::HashMap<String, (i64, bool)>> {
    let mut facts: std::collections::HashMap<String, (i64, bool)> =
        std::collections::HashMap::new();
    if page_ids.is_empty() {
        return Ok(facts);
    }
    // One pass over every link touching the set. The set
    // is one language group's pages (a wall read), so the
    // placeholder list stays small; the stamp comparison
    // runs per distinct source, cached.
    let placeholders = page_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT source_page_id, target_page_id, source_stamp
         FROM module_page_translation_links
         WHERE source_page_id IN ({placeholders})
            OR target_page_id IN ({placeholders})"
    );
    let mut stmt = conn.prepare(&sql)?;
    let bound: Vec<&dyn rusqlite::ToSql> = page_ids
        .iter()
        .chain(page_ids.iter())
        .map(|id| id as &dyn rusqlite::ToSql)
        .collect();
    let rows = stmt
        .query_map(bound.as_slice(), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let wanted: std::collections::HashSet<&str> =
        page_ids.iter().map(String::as_str).collect();
    let mut stamps: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    for (source, target, stamp) in rows {
        if wanted.contains(source.as_str()) {
            facts.entry(source.clone()).or_default().0 += 1;
        }
        if wanted.contains(target.as_str()) {
            let entry = facts.entry(target.clone()).or_default();
            entry.0 += 1;
            if !entry.1 {
                let current = match stamps.get(&source) {
                    Some(cached) => cached.clone(),
                    None => {
                        let read = page_content_stamp(conn, &source)?;
                        stamps.insert(source.clone(), read.clone());
                        read
                    }
                };
                entry.1 = current.as_deref() != Some(stamp.as_str());
            }
        }
    }
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Connection, String, String, String, String) {
        // One module, one draft version, two language
        // groups: zh holds pages A and B, en holds X and Y.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module = create_module(&conn, "M", "").unwrap();
        let draft = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        let a = append_page(&mut conn, &draft.id, "zh", "hash-a", "甲", "").unwrap();
        let b = append_page(&mut conn, &draft.id, "zh", "hash-b", "乙", "").unwrap();
        let x = append_page(&mut conn, &draft.id, "en", "hash-x", "Alpha", "").unwrap();
        let y = append_page(&mut conn, &draft.id, "en", "hash-y", "Beta", "").unwrap();
        (conn, a.id, b.id, x.id, y.id)
    }

    fn edit_title(conn: &Connection, page_id: &str, title: &str) {
        conn.execute(
            "UPDATE module_pages SET title = ?2 WHERE id = ?1",
            params![page_id, title],
        )
        .unwrap();
    }

    #[test]
    fn links_are_many_to_many_and_direction_is_the_users() {
        let (conn, a, b, x, y) = fixture();
        // One source, two targets (split translation).
        link_page_translation(&conn, &a, &x).unwrap();
        link_page_translation(&conn, &a, &y).unwrap();
        // Two sources, one target (merged translation).
        link_page_translation(&conn, &b, &x).unwrap();
        // The reverse direction is its own declaration.
        link_page_translation(&conn, &x, &a).unwrap();
        assert_eq!(list_page_translation_links(&conn, &a).unwrap().len(), 3);
        assert_eq!(list_page_translation_links(&conn, &x).unwrap().len(), 3);
        assert_eq!(list_page_translation_links(&conn, &y).unwrap().len(), 1);
        // Re-declaring a standing pair is idempotent and
        // returns the same link.
        let again = link_page_translation(&conn, &a, &x).unwrap();
        assert_eq!(list_page_translation_links(&conn, &a).unwrap().len(), 3);
        assert!(!again.stale);
        // Self-links and unknown pages are refused.
        assert!(link_page_translation(&conn, &a, &a).is_err());
        assert!(link_page_translation(&conn, &a, "no-such-page").is_err());
        assert!(link_page_translation(&conn, "no-such-page", &x).is_err());
        // Unlink removes exactly the named association.
        assert!(unlink_page_translation(&conn, &again.id).unwrap());
        assert!(!unlink_page_translation(&conn, &again.id).unwrap());
        assert_eq!(list_page_translation_links(&conn, &a).unwrap().len(), 2);
    }

    #[test]
    fn source_edit_marks_target_stale_until_reviewed() {
        let (conn, a, _b, x, _y) = fixture();
        let link = link_page_translation(&conn, &a, &x).unwrap();
        assert!(!link.stale);
        // The source moves: the target reads 待更新， the
        // source itself never does.
        edit_title(&conn, &a, "甲（改）");
        let links = list_page_translation_links(&conn, &x).unwrap();
        assert_eq!(links.len(), 1);
        assert!(links[0].stale);
        let facts = page_translation_facts(&conn, &[a.clone(), x.clone()]).unwrap();
        assert_eq!(facts[&a], (1, false));
        assert_eq!(facts[&x], (1, true));
        // Editing the target does not clear the mark.
        edit_title(&conn, &x, "Alpha (revised)");
        assert!(list_page_translation_links(&conn, &x).unwrap()[0].stale);
        // Review clears it and stamps the review time.
        let reviewed = review_translation_link(&conn, &link.id).unwrap().unwrap();
        assert!(!reviewed.stale);
        assert!(reviewed.reviewed_ms > 0);
        // The source moving again re-marks it; editing the
        // source back to the reviewed content clears it
        // without any review.
        edit_title(&conn, &a, "甲（再改）");
        assert!(list_page_translation_links(&conn, &x).unwrap()[0].stale);
        edit_title(&conn, &a, "甲（改）");
        assert!(!list_page_translation_links(&conn, &x).unwrap()[0].stale);
    }

    #[test]
    fn review_page_clears_every_incoming_link_only() {
        let (conn, a, b, x, y) = fixture();
        link_page_translation(&conn, &a, &x).unwrap();
        link_page_translation(&conn, &b, &x).unwrap();
        // Outgoing from x: reviewing x must not re-stamp
        // the link where x is the source.
        link_page_translation(&conn, &x, &y).unwrap();
        edit_title(&conn, &a, "甲（改）");
        edit_title(&conn, &b, "乙（改）");
        edit_title(&conn, &x, "Alpha (revised)");
        let facts = page_translation_facts(&conn, &[x.clone(), y.clone()]).unwrap();
        assert_eq!(facts[&x], (3, true));
        assert_eq!(facts[&y], (1, true));
        assert_eq!(review_page_translation_links(&conn, &x).unwrap(), 2);
        let facts = page_translation_facts(&conn, &[x.clone(), y.clone()]).unwrap();
        assert_eq!(facts[&x], (3, false));
        // y still waits on x: x's own review never touched
        // the x -> y stamp.
        assert_eq!(facts[&y], (1, true));
    }

    #[test]
    fn notes_and_content_pointer_moves_also_mark_stale() {
        let (conn, a, _b, x, _y) = fixture();
        link_page_translation(&conn, &a, &x).unwrap();
        // A notes-only edit (the fingerprint-pending road
        // moves no content pointer) still moves the stamp.
        conn.execute(
            "INSERT INTO module_page_contents(page_id, notes_text) VALUES(?1, '新讲稿')",
            params![a],
        )
        .unwrap();
        assert!(list_page_translation_links(&conn, &x).unwrap()[0].stale);
        review_page_translation_links(&conn, &x).unwrap();
        // And a content-pointer move (every content edit
        // road lands one) marks it again.
        conn.execute(
            "UPDATE module_pages SET content_hash = 'hash-a2' WHERE id = ?1",
            params![a],
        )
        .unwrap();
        assert!(list_page_translation_links(&conn, &x).unwrap()[0].stale);
    }

    #[test]
    fn link_reads_back_by_id_for_the_number_check() {
        let (conn, a, _b, x, _y) = fixture();
        let link = link_page_translation(&conn, &a, &x).unwrap();
        let read = translation_link_by_id(&conn, &link.id).unwrap().unwrap();
        assert_eq!(read.source_page_id, a);
        assert_eq!(read.target_page_id, x);
        assert!(translation_link_by_id(&conn, "no-such-link")
            .unwrap()
            .is_none());
    }

    #[test]
    fn unlinked_pages_have_no_facts() {
        let (conn, a, _b, x, _y) = fixture();
        let facts = page_translation_facts(&conn, &[a, x]).unwrap();
        assert!(facts.is_empty());
        assert!(page_translation_facts(&conn, &[]).unwrap().is_empty());
    }
}
