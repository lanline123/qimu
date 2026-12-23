//! Update-effect statistics (line C, 我方新增): what the
//! follow-latest machinery actually did for the user, in five
//! real counts — pages updated this month, showrooms and
//! products auto-updated this month, stale (pinned-behind)
//! pages, and content-package de-duplication with the space
//! it saved. Nothing here is estimated: every number is a
//! count over stored rows, and a library with no data reads
//! zero across the board.
//!
//! Four of the five counts derive from state that already
//! exists (page timestamps, index entries, content hashes).
//! The auto-update counts cannot: once a new formal version
//! lands, a follow-latest entry simply resolves to it and
//! leaves no trace of the moment it changed. Those two ride
//! the `update_effect_events` ledger (schema 24), appended
//! by the formalize paths at the moment a version becomes
//! the module's effective latest — so the ledger only ever
//! records from the day this build first ran on the library
//! (`events_since_ms` names that day; before it the honest
//! count is zero, never a backfilled guess).

use super::*;
use std::collections::{HashMap, HashSet};

/// The five update-effect counts, as the home face shows
/// them. `dedup_saved_bytes` is filled by the Store wrapper
/// (it needs blob sizes); the connection-level read leaves
/// it zero and hands the duplicated hashes back instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateEffectStats {
    /// The month window's start (epoch ms, inclusive) the
    /// three monthly counts were taken over.
    pub month_start_ms: i64,
    /// Distinct page entities, referenced by an active
    /// formal version, whose content or metadata changed
    /// inside the month window.
    pub pages_updated_this_month: i64,
    /// Distinct showrooms auto-updated inside the window:
    /// a module they follow at latest gained a new effective
    /// latest formal version (event ledger).
    pub auto_updated_showrooms_this_month: i64,
    /// Distinct products auto-updated inside the window,
    /// same ledger and caliber as the showrooms.
    pub auto_updated_products_this_month: i64,
    /// Distinct page entities an index's main head pins
    /// fixed to a formal version that is no longer the
    /// module's effective latest — pages still presented
    /// from a superseded version.
    pub stale_pages: i64,
    /// Content packages not stored again because an
    /// identical package already existed: for every content
    /// hash carried by n page entities, n-1.
    pub dedup_files: i64,
    /// Bytes those de-duplicated packages would have taken:
    /// sum of (n-1) x package size over the same groups.
    /// A package whose blob cannot be read contributes its
    /// file count but no bytes — never an invented size.
    pub dedup_saved_bytes: i64,
    /// When the event ledger started recording on this
    /// library (its first row), or None while it is empty.
    /// The auto-update counts are only meaningful from this
    /// moment on; the face says so instead of implying a
    /// full history.
    pub events_since_ms: Option<i64>,
}

/// Start of the calendar month containing `now_ms`, in the
/// client's standing display zone (UTC+8, the `fmt_time`
/// caliber), as epoch ms. Pure, so the month boundary is
/// testable without a clock.
pub fn month_start_ms_utc8(now_ms: i64) -> i64 {
    const OFFSET_MS: i64 = 8 * 3600 * 1000;
    let shifted = now_ms + OFFSET_MS;
    let days = shifted.div_euclid(86_400_000);
    let (year, month, _day) = civil_from_days(days);
    // Days from the epoch to the first of this month:
    // Howard Hinnant's days_from_civil, the inverse of the
    // schema module's civil_from_days.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * mp + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let first_days = era * 146_097 + doe - 719_468;
    first_days * 86_400_000 - OFFSET_MS
}

/// Whether a table exists on this connection. The event
/// recorder runs inside canonical transactions, which also
/// run on connections that carry only the canonical tables
/// (module-model tests, submission landing): the showroom
/// and product tables are the Store schema's, and their
/// absence means there is nothing to auto-update, not an
/// error.
fn table_exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        params![name],
        |r| r.get(0),
    )
}

/// Indexes whose main head references `module_id`, split
/// by entry policy: (follow-latest, fixed). The caliber
/// is the working face only -- each index's `main` branch
/// head entries, trashed indexes excluded; historical
/// commits, other branches and the pin board are not
/// scanned, exactly as the auto-update recorder below
/// judges what a new latest re-resolves. Entry policy is
/// judged by the one standing reader
/// (`entry_policy_is_latest`: `{"mode":"latest"}` follows,
/// anything else -- `{"mode":"fixed"}`, an empty or
/// malformed policy -- is fixed), never re-parsed here.
/// An index holding both a latest and a fixed entry for
/// the module stands in both lists: both facts are true
/// of it, and each count answers its own question.
fn main_head_reference_index_ids(
    conn: &Connection,
    module_id: &str,
) -> rusqlite::Result<(Vec<String>, Vec<String>)> {
    let mut stmt = conn.prepare(
        "SELECT b.index_id, e.policy_json FROM module_index_branches b
         JOIN module_index_entries e ON e.commit_id = b.head_commit_id
         WHERE b.name='main' AND e.module_id=?1
           AND NOT EXISTS (SELECT 1 FROM module_index_trash t WHERE t.index_id=b.index_id)",
    )?;
    let rows = stmt.query_map(params![module_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut latest: Vec<String> = Vec::new();
    let mut fixed: Vec<String> = Vec::new();
    for row in rows {
        let (index_id, policy_json) = row?;
        let bucket = if entry_policy_is_latest(&policy_json) {
            &mut latest
        } else {
            &mut fixed
        };
        if !bucket.contains(&index_id) {
            bucket.push(index_id);
        }
    }
    Ok((latest, fixed))
}

/// Indexes whose main head follows `module_id` at latest —
/// the indexes a new effective-latest version silently
/// re-resolves.
fn follow_latest_index_ids(
    conn: &Connection,
    module_id: &str,
) -> rusqlite::Result<Vec<String>> {
    Ok(main_head_reference_index_ids(conn, module_id)?.0)
}

/// The republish impact counts for one module (ruling
/// 2026-12-21: the republish confirm names what a new
/// latest would move): (indexes referencing the module
/// at follow-latest, indexes referencing it fixed,
/// showrooms presenting a follow-latest index of it,
/// showrooms presenting a fixed one). Index caliber as
/// `main_head_reference_index_ids` (main head, working
/// face, trashed excluded).
///
/// Showrooms reference no module directly: a showroom
/// anchors one canonical index (`showroom.canon_index_id`)
/// and presents through it, so the showroom counts are
/// derived through that anchor -- distinct showrooms
/// whose anchored index stands in each bucket (a
/// showroom whose index holds both policies counts in
/// both). That derivation is an approximation of the
/// presented face, stated plainly: the publish strategy
/// (reviewed / frozen), the pin board and a frozen
/// manifest can hold a showroom's presentation behind
/// its index's main head, so a counted showroom may not
/// actually move when a new latest lands. The counts
/// answer "associated through the anchor", the same
/// caliber the auto-update recorder uses; they never
/// promise the rendered outcome. A connection without
/// the showroom table (canonical-only tests) counts
/// zero showrooms, not an error.
pub fn module_reference_counts(
    conn: &Connection,
    module_id: &str,
) -> rusqlite::Result<(i64, i64, i64, i64)> {
    let (latest, fixed) = main_head_reference_index_ids(conn, module_id)?;
    let showrooms = |index_ids: &[String]| -> rusqlite::Result<i64> {
        if index_ids.is_empty() || !table_exists(conn, "showroom")? {
            return Ok(0);
        }
        // A local showroom anchors a release id, not the
        // index: reach it through showroom_releases -> tag.
        let mut stmt = conn.prepare(if table_exists(conn, "showroom_releases")? {
            "SELECT id FROM showroom WHERE canon_index_id=?1
             UNION SELECT sr.showroom_id FROM showroom_releases sr
             JOIN module_index_release_tags t ON t.id=sr.release_id
             JOIN showroom s ON s.id=sr.showroom_id WHERE t.index_id=?1"
        } else {
            "SELECT id FROM showroom WHERE canon_index_id=?1"
        })?;
        let mut seen: HashSet<String> = HashSet::new();
        for index_id in index_ids {
            let rows = stmt.query_map(params![index_id], |r| {
                r.get::<_, String>(0)
            })?;
            for row in rows {
                seen.insert(row?);
            }
        }
        Ok(seen.len() as i64)
    };
    Ok((
        latest.len() as i64,
        fixed.len() as i64,
        showrooms(&latest)?,
        showrooms(&fixed)?,
    ))
}

/// Append the auto-update events for `version_id` becoming
/// its module's effective latest (the caller has verified
/// the before/after latest actually changed to this
/// version): one row per showroom presenting a
/// follow-latest index of the module, one per product
/// carrying such an index as a material. Row ids are
/// deterministic per (kind, object, version), so a retried
/// formalize can never double-count the same landing.
/// Runs inside the caller's transaction — the events land
/// or roll back with the version itself.
pub(crate) fn record_auto_update_events(
    conn: &Connection,
    module_id: &str,
    version_id: &str,
) -> rusqlite::Result<()> {
    if !table_exists(conn, "update_effect_events")? {
        return Ok(());
    }
    let index_ids = follow_latest_index_ids(conn, module_id)?;
    if index_ids.is_empty() {
        return Ok(());
    }
    let now = crate::auth::now_ms();
    let mut objects: Vec<(&str, String)> = Vec::new();
    if table_exists(conn, "showroom")? {
        let mut stmt = conn.prepare(if table_exists(conn, "showroom_releases")? {
            "SELECT id FROM showroom WHERE canon_index_id=?1
             UNION SELECT sr.showroom_id FROM showroom_releases sr
             JOIN module_index_release_tags t ON t.id=sr.release_id
             JOIN showroom s ON s.id=sr.showroom_id WHERE t.index_id=?1"
        } else {
            "SELECT id FROM showroom WHERE canon_index_id=?1"
        })?;
        for index_id in &index_ids {
            let rows = stmt.query_map(params![index_id], |r| {
                r.get::<_, String>(0)
            })?;
            for row in rows {
                objects.push(("showroom", row?));
            }
        }
    }
    if table_exists(conn, "product_materials")? {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT product_id FROM product_materials
             WHERE ref_kind='module_index' AND ref_id=?1",
        )?;
        for index_id in &index_ids {
            let rows = stmt.query_map(params![index_id], |r| {
                r.get::<_, String>(0)
            })?;
            for row in rows {
                objects.push(("product", row?));
            }
        }
    }
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for (kind, object_id) in objects {
        if !seen.insert((kind.to_string(), object_id.clone())) {
            continue;
        }
        conn.execute(
            "INSERT OR IGNORE INTO update_effect_events
             (id, kind, object_id, module_id, version_id, created_ms)
             VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                format!("{kind}:{object_id}:{version_id}"),
                kind,
                object_id,
                module_id,
                version_id,
                now
            ],
        )?;
    }
    Ok(())
}

/// The before/after gate the formalize paths share: call
/// with the effective latest captured before the version
/// turned formal; records the auto-update events only when
/// the effective latest actually moved onto this version
/// (a formalize under an older number, or one landing
/// while an in-use pin holds an older version, changes
/// nothing anyone follows — and records nothing).
pub(crate) fn record_auto_update_if_latest_moved(
    conn: &Connection,
    module_id: &str,
    version_id: &str,
    latest_before: Option<&str>,
) -> rusqlite::Result<()> {
    if latest_before == Some(version_id) {
        return Ok(());
    }
    let latest_after = latest_active_formal_version(conn, module_id)?;
    if latest_after.as_ref().map(|v| v.id.as_str()) != Some(version_id) {
        return Ok(());
    }
    record_auto_update_events(conn, module_id, version_id)
}

/// The connection-level read: every count except the saved
/// bytes, plus the duplicated content hashes with their
/// extra-copy counts for the Store wrapper to size.
pub fn update_effect_stats(
    conn: &Connection,
    month_start_ms: i64,
) -> rusqlite::Result<(UpdateEffectStats, Vec<(String, i64)>)> {
    // Pages updated this month: entities an active formal
    // version references, changed inside the window. The
    // change stamp is the later of the entity row and its
    // content record — a content replace stamps both, a
    // metadata edit only the row, a notes edit the record.
    let pages_updated_this_month: i64 = conn.query_row(
        "SELECT COUNT(DISTINCT p.id) FROM module_pages p
         JOIN module_page_references r ON r.page_id = p.id
         JOIN module_page_groups g ON g.id = r.group_id
         JOIN module_language_contents l ON l.id = g.language_content_id
         JOIN module_versions v ON v.id = l.version_id
         LEFT JOIN module_page_contents c ON c.page_id = p.id
         WHERE v.kind='formal'
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions x WHERE x.version_id = v.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id = v.id)
           AND NOT EXISTS (SELECT 1 FROM module_trash m WHERE m.module_id = v.module_id)
           AND MAX(p.updated_ms, COALESCE(c.updated_ms, 0)) >= ?1",
        params![month_start_ms],
        |r| r.get(0),
    )?;

    // Auto-updated showrooms / products: distinct objects
    // in the event ledger inside the window. An empty or
    // not-yet-created ledger reads zero — the counts are
    // never backfilled from state.
    let (auto_showrooms, auto_products, events_since_ms) =
        if table_exists(conn, "update_effect_events")? {
            let count = |kind: &str| -> rusqlite::Result<i64> {
                conn.query_row(
                    "SELECT COUNT(DISTINCT object_id) FROM update_effect_events
                     WHERE kind=?1 AND created_ms >= ?2",
                    params![kind, month_start_ms],
                    |r| r.get(0),
                )
            };
            let since: Option<i64> = conn.query_row(
                "SELECT MIN(created_ms) FROM update_effect_events",
                [],
                |r| r.get(0),
            )?;
            (count("showroom")?, count("product")?, since)
        } else {
            (0, 0, None)
        };

    // Stale pages: main-head entries pinned fixed to a
    // version that is no longer the module's effective
    // latest; the distinct page entities those versions
    // present (in the entry's language group when it has
    // one, else every group the version carries).
    let stale_pages = stale_page_count(conn)?;

    // De-duplication: content hashes carried by more than
    // one page entity. The content-addressed store keeps
    // one file per hash, so every extra carrier is a file
    // not stored again.
    let mut stmt = conn.prepare(
        "SELECT content_hash, COUNT(*) FROM module_page_contents
         WHERE content_hash <> '' GROUP BY content_hash HAVING COUNT(*) > 1",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    let mut dedup_groups: Vec<(String, i64)> = Vec::new();
    let mut dedup_files: i64 = 0;
    for row in rows {
        let (hash, carriers) = row?;
        dedup_files += carriers - 1;
        dedup_groups.push((hash, carriers - 1));
    }

    Ok((
        UpdateEffectStats {
            month_start_ms,
            pages_updated_this_month,
            auto_updated_showrooms_this_month: auto_showrooms,
            auto_updated_products_this_month: auto_products,
            stale_pages,
            dedup_files,
            dedup_saved_bytes: 0,
            events_since_ms,
        },
        dedup_groups,
    ))
}

/// Distinct page entities presented from superseded fixed
/// pins (see `UpdateEffectStats::stale_pages`).
fn stale_page_count(conn: &Connection) -> rusqlite::Result<i64> {
    let mut stmt = conn.prepare(
        "SELECT e.module_id, e.version_id, e.language, e.policy_json
         FROM module_index_branches b
         JOIN module_index_entries e ON e.commit_id = b.head_commit_id
         WHERE b.name='main'
           AND NOT EXISTS (SELECT 1 FROM module_index_trash t WHERE t.index_id=b.index_id)",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    let mut latest_by_module: HashMap<String, Option<String>> = HashMap::new();
    let mut stale_versions: Vec<(String, String)> = Vec::new();
    for row in rows {
        let (module_id, version_id, language, policy_json) = row?;
        if entry_policy_is_latest(&policy_json) {
            continue;
        }
        if !latest_by_module.contains_key(&module_id) {
            let latest = latest_active_formal_version(conn, &module_id)?
                .map(|v| v.id);
            latest_by_module.insert(module_id.clone(), latest);
        }
        let latest = latest_by_module.get(&module_id).cloned().flatten();
        // A fixed pin on the effective latest is current;
        // a pin whose module has no active formal at all
        // presents nothing current either, so it counts.
        if latest.as_deref() != Some(version_id.as_str()) {
            let seat = (version_id, language);
            if !stale_versions.contains(&seat) {
                stale_versions.push(seat);
            }
        }
    }
    let mut pages: HashSet<String> = HashSet::new();
    for (version_id, language) in stale_versions {
        let mut stmt = conn.prepare(
            "SELECT r.page_id FROM module_page_references r
             JOIN module_page_groups g ON g.id = r.group_id
             JOIN module_language_contents l ON l.id = g.language_content_id
             WHERE l.version_id=?1 AND (?2='' OR l.language=?2)",
        )?;
        let rows = stmt.query_map(params![version_id, language], |r| {
            r.get::<_, String>(0)
        })?;
        let mut found: Vec<String> = Vec::new();
        for row in rows {
            found.push(row?);
        }
        if found.is_empty() && !language.is_empty() {
            // The pinned version carries no group in the
            // entry's language; resolution falls back to a
            // group it does carry, so count those pages.
            let mut stmt = conn.prepare(
                "SELECT r.page_id FROM module_page_references r
                 JOIN module_page_groups g ON g.id = r.group_id
                 JOIN module_language_contents l ON l.id = g.language_content_id
                 WHERE l.version_id=?1",
            )?;
            let rows = stmt.query_map(params![version_id], |r| {
                r.get::<_, String>(0)
            })?;
            for row in rows {
                found.push(row?);
            }
        }
        pages.extend(found);
    }
    Ok(pages.len() as i64)
}

#[cfg(test)]
mod update_stats_tests {
    use super::*;

    #[test]
    fn month_start_is_the_utc8_calendar_month() {
        // 2026-12-19 12:00 +08 -> 2026-12-01 00:00 +08.
        assert_eq!(month_start_ms_utc8(1_797_652_800_000), 1_796_054_400_000);
        // 2027-01-01 00:30 +08 is already January locally
        // while still December in UTC.
        assert_eq!(
            month_start_ms_utc8(1_798_734_600_000),
            1_798_732_800_000
        );
    }

    #[test]
    fn empty_library_reads_zero_everywhere() {
        let conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let (stats, groups) = update_effect_stats(&conn, 1_000).unwrap();
        assert_eq!(stats.pages_updated_this_month, 0);
        assert_eq!(stats.auto_updated_showrooms_this_month, 0);
        assert_eq!(stats.auto_updated_products_this_month, 0);
        assert_eq!(stats.stale_pages, 0);
        assert_eq!(stats.dedup_files, 0);
        assert_eq!(stats.events_since_ms, None);
        assert!(groups.is_empty());
    }

    /// One module with a formal v1 and a draft v2, a
    /// follow-latest index presented by a showroom and
    /// carried by a product, and a second index pinning v1
    /// fixed. Page p2 shares p1's content package.
    fn fixture() -> (Connection, String, String) {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        // The Store schema's tables, minimal shape: the
        // recorder only reads these columns.
        conn.execute_batch(
            "CREATE TABLE showroom(id TEXT PRIMARY KEY, canon_index_id TEXT);
             CREATE TABLE product_materials(
                id TEXT PRIMARY KEY, product_id TEXT NOT NULL,
                ref_kind TEXT NOT NULL DEFAULT '', ref_id TEXT NOT NULL DEFAULT '');",
        )
        .unwrap();
        let module = create_module(&conn, "M", "").unwrap();
        let v1 = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        let p1 = append_page(&mut conn, &v1.id, "zh", "h1", "P1", "").unwrap();
        formalize_version(&mut conn, &v1.id, Increment::Minor).unwrap();
        let v2 = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        let p2 = append_page(&mut conn, &v2.id, "zh", "h1", "P2", "").unwrap();
        let p3 = append_page(&mut conn, &v2.id, "zh", "h2", "P3", "").unwrap();
        for (page, hash, updated) in [
            (&p1.id, "h1", 2_000_i64),
            (&p2.id, "h1", 2_000),
            (&p3.id, "h2", 500),
        ] {
            conn.execute(
                "INSERT INTO module_page_contents(page_id, content_hash, updated_ms)
                 VALUES(?1,?2,?3)
                 ON CONFLICT(page_id) DO UPDATE SET
                    content_hash=excluded.content_hash,
                    updated_ms=excluded.updated_ms",
                params![page, hash, updated],
            )
            .unwrap();
            conn.execute(
                "UPDATE module_pages SET updated_ms=?2 WHERE id=?1",
                params![page, updated],
            )
            .unwrap();
        }
        let follow = create_index(&mut conn, "follow").unwrap();
        commit_index_entries(
            &mut conn,
            &follow,
            "main",
            "tester",
            "seed",
            &[ModuleIndexEntry {
                version_id: v1.id.clone(),
                language: "zh".into(),
                policy_json: "{\"mode\":\"latest\"}".into(),
                entry_json: "{}".into(),
            }],
        )
        .unwrap();
        let pinned = create_index(&mut conn, "pinned").unwrap();
        commit_index_entries(
            &mut conn,
            &pinned,
            "main",
            "tester",
            "seed",
            &[ModuleIndexEntry {
                version_id: v1.id.clone(),
                language: "zh".into(),
                policy_json: "{\"mode\":\"locked\"}".into(),
                entry_json: "{}".into(),
            }],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO showroom(id, canon_index_id) VALUES('s1',?1)",
            params![follow],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO product_materials(id, product_id, ref_kind, ref_id)
             VALUES('pm1','prod1','module_index',?1)",
            params![follow],
        )
        .unwrap();
        (conn, module.id, v2.id)
    }

    #[test]
    fn counts_derive_from_state_and_events_from_landings() {
        let (mut conn, module_id, v2_id) = fixture();
        // Before the draft lands: only v1's page is an
        // active-formal page updated in the window, the
        // fixed pin is still current, nothing has been
        // auto-updated, and p2's shared package is one
        // de-duplicated file.
        let (stats, groups) = update_effect_stats(&conn, 1_000).unwrap();
        assert_eq!(stats.pages_updated_this_month, 1);
        assert_eq!(stats.auto_updated_showrooms_this_month, 0);
        assert_eq!(stats.auto_updated_products_this_month, 0);
        assert_eq!(stats.stale_pages, 0);
        assert_eq!(stats.dedup_files, 1);
        assert_eq!(groups, vec![("h1".to_string(), 1)]);
        assert_eq!(stats.events_since_ms, None);

        // The draft formalizes and becomes the effective
        // latest: the showroom and the product following
        // the module were auto-updated by that landing,
        // the fixed pin now presents a stale page, and
        // v2's in-window page joins the monthly count
        // (p3 predates the window).
        formalize_version(&mut conn, &v2_id, Increment::Minor).unwrap();
        let (stats, _) = update_effect_stats(&conn, 1_000).unwrap();
        assert_eq!(stats.pages_updated_this_month, 2);
        assert_eq!(stats.auto_updated_showrooms_this_month, 1);
        assert_eq!(stats.auto_updated_products_this_month, 1);
        assert_eq!(stats.stale_pages, 1);
        assert!(stats.events_since_ms.is_some());

        // A later landing under an older exact number does
        // not move the effective latest and records no
        // further auto-update.
        let v3 = create_version(&conn, &module_id, VersionKind::Draft, None).unwrap();
        formalize_version_with_number(&conn, &v3.id, "0.9.0").unwrap();
        let (stats, _) = update_effect_stats(&conn, 1_000).unwrap();
        assert_eq!(stats.auto_updated_showrooms_this_month, 1);
        assert_eq!(stats.auto_updated_products_this_month, 1);
    }
}
