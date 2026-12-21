//! Image identity is separate from slide identity. Only explicit choices
//! and recorded in-place replacements can change the bytes used by import.
use super::*;
use crate::module_model as model;
use rusqlite::OptionalExtension;

/// Candidate fragments examined per incoming slide when looking
/// for a structurally identical page. Beyond this the shape is
/// too common to ask about reliably, so the question is skipped
/// (the import itself is never blocked).
const MAX_CANDIDATE_FRAGMENTS: usize = 64;
/// Candidate pictures actually decoded and similarity-checked
/// per incoming picture.
const MAX_CANDIDATE_DECODES: usize = 32;

impl Store {
    /// One hop of the recorded preference for `hash`, with an
    /// explicit priority: an explicit user choice outranks an
    /// in-place compression record, which outranks a derivative
    /// registration. A derivative that was registered from
    /// several distinct originals is ambiguous and yields no
    /// preference instead of an arbitrary original.
    fn preferred_picture_step(&self, hash: &str) -> SResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT preferred FROM (
                    SELECT preferred, 0 AS priority FROM media_import_choices
                    WHERE incoming=?1
                    UNION ALL
                    SELECT new_hash, 1 FROM (
                        SELECT new_hash FROM media_inplace_log WHERE orig_hash=?1
                        AND NOT EXISTS(SELECT 1 FROM media_import_choices WHERE incoming=new_hash)
                        ORDER BY created_ms DESC LIMIT 1
                    )
                    UNION ALL
                    SELECT orig_hash, 2 FROM media_derivatives
                    WHERE derived_hash=?1
                    AND (SELECT COUNT(DISTINCT orig_hash) FROM media_derivatives
                         WHERE derived_hash=?1) = 1
                    GROUP BY orig_hash
                 )
                 ORDER BY priority LIMIT 1",
                [hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)
    }

    /// The recorded preference followed to its end: compressing
    /// A→B and later B→C leaves import of A preferring C, even
    /// if an older choice row still names B. A cycle (or an
    /// implausibly long chain) yields no preference rather than
    /// guessing.
    fn preferred_picture(&self, hash: &str) -> SResult<Option<String>> {
        let mut current = hash.to_string();
        let mut seen = HashSet::new();
        seen.insert(current.clone());
        for _ in 0..16 {
            let Some(next) = self.preferred_picture_step(&current)? else {
                return Ok(if current == hash { None } else { Some(current) });
            };
            if !seen.insert(next.clone()) {
                return Ok(None);
            }
            current = next;
        }
        Ok(None)
    }

    /// Rewrite incoming pictures to their recorded preferred
    /// bytes. Fail-open by design: this subsystem must never
    /// fail an import, so any error (a broken registry row, an
    /// unreadable target, a scan failure) leaves that picture
    /// importing independently instead of aborting the deck.
    /// The interactive importer surfaces quality-check failures
    /// to the user before this runs; silent degradation here is
    /// the last resort for non-interactive paths.
    pub(crate) fn apply_import_quality(&self, pkg: &mut Package) -> SResult<bool> {
        let configured: bool = match self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM media_inplace_log)
             OR EXISTS(SELECT 1 FROM media_import_choices) OR EXISTS(SELECT 1 FROM media_derivatives)", [], |r| r.get(0)
        ) {
            Ok(configured) => configured,
            Err(_) => return Ok(false),
        };
        if !configured {
            return Ok(false);
        }
        let mut changed = false;
        let mut scanned = false;
        for (name, bytes) in &mut pkg.parts {
            if !name.starts_with("ppt/media/")
                || !matches!(ext_format(name).as_str(), "jpeg" | "png")
            {
                continue;
            }
            let hash = sha256_hex(bytes);
            let target = match self.preferred_picture(&hash) {
                Ok(Some(target)) => target,
                // No preference, or the registry read failed:
                // import this picture as it stands.
                _ => continue,
            };
            if !scanned {
                // Nothing has been rewritten yet, so a scan
                // failure degrades the whole deck cleanly.
                if self.scan_media().is_err() {
                    return Ok(false);
                }
                scanned = true;
            }
            // A preference never resurrects an orphan or a historical blob.
            let live: bool = match self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM fragment_media f JOIN module_page_contents c
                 ON f.fragment_hash=c.content_hash WHERE f.media_hash=?1)",
                [&target],
                |r| r.get(0),
            ) {
                Ok(live) => live,
                Err(_) => continue,
            };
            if !live {
                continue;
            }
            let Ok(replacement) = self.media_part_bytes(&target) else {
                continue;
            };
            if sha256_hex(&replacement) != target
                || media_format(name, &replacement) != media_format(name, bytes)
            {
                continue;
            }
            *bytes = replacement;
            changed = true;
        }
        Ok(changed)
    }
}

// The UI can inspect a proposal but cannot manufacture or mutate its payload.
pub struct PictureChoice {
    pub label: String,
    pub can_upgrade: bool,
    incoming: Vec<u8>,
    current: String,
    affected: Vec<(String, String)>,
    versions: HashSet<String>,
}

fn sample(data: &[u8]) -> Option<Vec<u8>> {
    let (w, h) = image_dimensions(data, "jpeg")?;
    if w < 64 || h < 64 || w.checked_mul(h)? > 24_000_000 || jpeg_requires_metadata(data) {
        return None;
    }
    let img = image::load_from_memory_with_format(data, image::ImageFormat::Jpeg).ok()?;
    Some(
        img.resize_exact(96, 96, image::imageops::FilterType::Triangle)
            .into_rgb8()
            .into_raw(),
    )
}

fn similar(a: &[u8], b: &[u8]) -> bool {
    let mut error = 0usize;
    for (&x, &y) in a.iter().zip(b) {
        let d = x.abs_diff(y) as usize;
        if d > 24 {
            return false;
        }
        error += d;
    }
    error <= a.len() * 2
}

fn impact(plan: &CanonOriginalPlan) -> (Vec<(String, String)>, HashSet<String>) {
    let mut pages = Vec::new();
    let mut versions = HashSet::new();
    for page in &plan.pages {
        pages.push((page.page_id.clone(), page.content_hash.clone()));
        versions.extend(
            page.formal_version_ids
                .iter()
                .chain(&page.draft_version_ids)
                .cloned(),
        );
    }
    pages.sort();
    (pages, versions)
}

// Ignore JPEG bytes only in this candidate index. The canonical slide
// fingerprint is always computed with the actual chosen picture bytes.
fn image_slots(pkg: &Package, part: &str) -> HashMap<String, String> {
    rels_map(pkg, part)
        .into_iter()
        .filter(|(_, name)| {
            name.starts_with("ppt/media/")
                && pkg
                    .parts
                    .get(name)
                    .is_some_and(|b| b.starts_with(&[0xff, 0xd8, 0xff]))
        })
        .collect()
}

fn shape(pkg: &mut Package, part: &str, slots: &HashMap<String, String>) -> String {
    let mut saved = HashMap::new();
    for name in slots.values() {
        saved
            .entry(name)
            .or_insert_with(|| std::mem::take(pkg.parts.get_mut(name).unwrap()));
    }
    let key = crate::pptx::page_fingerprint(pkg, part);
    for (name, bytes) in saved {
        *pkg.parts.get_mut(name).unwrap() = bytes;
    }
    key
}

impl Store {
    fn comparable_images(&self, pkg: &mut Package) -> SResult<HashMap<String, HashSet<String>>> {
        self.conn
            .execute(
                "DELETE FROM media_slide_shapes WHERE fragment_hash NOT IN
            (SELECT content_hash FROM module_page_contents)",
                [],
            )
            .map_err(db_err)?;
        let mut missing = self.conn.prepare("SELECT DISTINCT fragment_hash FROM fragment_media
            WHERE format='jpeg' AND fragment_hash NOT IN (SELECT fragment_hash FROM media_slide_shapes)")
            .map_err(db_err)?;
        let hashes = missing
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        drop(missing);
        // Index every unindexed fragment in one transaction
        // instead of one autocommit per fragment. A fragment
        // that cannot yield a shape (unreadable, unparseable,
        // not exactly one slide) gets a sentinel row with an
        // empty shape — a real shape is a SHA-256 hex string,
        // so the sentinel can never match a query — instead of
        // being retried on every import. The fragment hash is
        // a content address, so that verdict cannot go stale.
        let mut rows: Vec<(String, String)> = Vec::with_capacity(hashes.len());
        for hash in hashes {
            let key = (|| -> Option<String> {
                let bytes = self.file_get(&hash).ok()?;
                let mut fragment = Package::load(&bytes).ok()?;
                let parts = crate::pptx::slide_parts(&fragment).ok()?;
                let [(part, _)] = parts.as_slice() else {
                    return None;
                };
                let slots = image_slots(&fragment, part);
                Some(shape(&mut fragment, part, &slots))
            })()
            .unwrap_or_default();
            rows.push((hash, key));
        }
        if !rows.is_empty() {
            let tx = self.conn.unchecked_transaction().map_err(db_err)?;
            {
                let mut insert = tx
                    .prepare("INSERT OR IGNORE INTO media_slide_shapes VALUES(?1,?2)")
                    .map_err(db_err)?;
                for (hash, key) in &rows {
                    insert.execute(params![hash, key]).map_err(db_err)?;
                }
            }
            tx.commit().map_err(db_err)?;
        }
        let mut candidates = HashMap::<String, HashSet<String>>::new();
        for (part, _) in crate::pptx::slide_parts(pkg)? {
            let slots = image_slots(pkg, &part);
            if slots.is_empty() {
                continue;
            }
            let key = shape(pkg, &part, &slots);
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT fragment_hash FROM media_slide_shapes WHERE shape=?1
                     ORDER BY fragment_hash LIMIT ?2",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![key, (MAX_CANDIDATE_FRAGMENTS + 1) as i64], |r| {
                    r.get::<_, String>(0)
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            if rows.len() > MAX_CANDIDATE_FRAGMENTS {
                // Too many structurally identical pages: a
                // subset could make one candidate look unique
                // when it is not, so skip the question for
                // this slide instead of guessing.
                continue;
            }
            for row in rows {
                let Ok(bytes) = self.file_get(&row) else {
                    continue;
                };
                let Ok(old) = Package::load(&bytes) else {
                    continue;
                };
                let Ok(parts) = crate::pptx::slide_parts(&old) else {
                    continue;
                };
                let [(old_part, _)] = parts.as_slice() else {
                    continue;
                };
                let prior = image_slots(&old, old_part);
                if slots.len() != prior.len() || !slots.keys().all(|id| prior.contains_key(id)) {
                    continue;
                }
                for (id, name) in &slots {
                    candidates
                        .entry(sha256_hex(&pkg.parts[name]))
                        .or_default()
                        .insert(sha256_hex(&old.parts[&prior[id]]));
                }
            }
        }
        Ok(candidates)
    }
}

impl Store {
    /// Restore accepts only the exact source of an in-place operation.
    /// Visual similarity merely offers a choice in the interactive importer.
    pub fn picture_choices(&self, bytes: &[u8], restore: bool) -> SResult<Vec<PictureChoice>> {
        let mut pkg = Package::load(bytes)?;
        let mut choices = Vec::new();
        let mut seen = HashSet::new();
        // One picture's failure must not sink the others; the
        // first error is reported only when nothing at all
        // could be offered (restore would otherwise claim no
        // match exists).
        let mut first_error: Option<String> = None;
        let incoming = package_media(&pkg);
        if !incoming.iter().any(|p| p.format == "jpeg") {
            return Ok(choices);
        }
        let inventory = self.list_media()?;
        let live: HashMap<_, _> = inventory
            .iter()
            .filter(|m| m.ref_fragments > 0)
            .map(|m| (m.hash.as_str(), m))
            .collect();
        let comparable = if restore || incoming.iter().all(|p| live.contains_key(p.hash.as_str())) {
            HashMap::new()
        } else {
            self.comparable_images(&mut pkg)?
        };
        for p in incoming {
            if p.format != "jpeg"
                || !seen.insert(p.hash.clone())
                || live.contains_key(p.hash.as_str())
            {
                continue;
            }
            let recorded = match self.preferred_picture(&p.hash) {
                Ok(recorded) => recorded,
                Err(error) => {
                    first_error.get_or_insert(error);
                    continue;
                }
            };
            // A recorded preference whose target is no longer
            // live must not silently bypass the question: the
            // picture falls through to the similarity check
            // like an unrecorded one, and a fresh answer
            // replaces the stale row.
            let recorded = recorded.filter(|hash| restore || live.contains_key(hash.as_str()));
            if restore {
                let Some(ref hash) = recorded else { continue };
                let exact: bool = match self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM media_inplace_log WHERE orig_hash=?1 AND new_hash=?2)",
                    params![p.hash, hash], |r| r.get(0)
                ) {
                    Ok(exact) => exact,
                    Err(error) => {
                        first_error.get_or_insert(db_err(error));
                        continue;
                    }
                };
                if !exact {
                    continue;
                }
            } else if recorded.is_some() {
                continue;
            }
            let mut candidates = Vec::new();
            if let Some(ref hash) = recorded {
                if let Some(m) = live.get(hash.as_str()) {
                    candidates.push(*m);
                }
            } else {
                let Some(matches) = comparable.get(&p.hash) else {
                    continue;
                };
                let Some(src) = sample(&pkg.parts[&p.part_name]) else {
                    continue;
                };
                // Deterministic order and a hard decode cap:
                // an oversized plausible set skips the question
                // entirely instead of stalling the import or
                // judging uniqueness from a subset.
                let mut matches: Vec<&String> = matches.iter().collect();
                matches.sort();
                let plausible: Vec<&MediaItem> = matches
                    .iter()
                    .filter_map(|key| live.get(key.as_str()).copied())
                    .filter(|m| {
                        m.format == "jpeg"
                            && m.inplace.is_none()
                            && (m.width * p.height - m.height * p.width).abs()
                                <= m.width.max(p.width)
                    })
                    .collect();
                if plausible.len() > MAX_CANDIDATE_DECODES {
                    continue;
                }
                for m in plausible {
                    let Ok(bytes) = self.media_part_bytes(&m.hash) else {
                        continue;
                    };
                    if sample(&bytes).is_some_and(|old| similar(&src, &old)) {
                        candidates.push(m);
                    }
                }
            }
            let [m] = candidates.as_slice() else { continue };
            let plan = match self.plan_original(
                &m.hash,
                MediaTier::Ppi150,
                OriginalPlanMode::Preview,
                MediaCompressOptions::AUTOMATIC,
            ) {
                Ok(plan) => plan,
                Err(error) => {
                    first_error.get_or_insert(error);
                    continue;
                }
            };
            let (affected, versions) = impact(&plan);
            choices.push(PictureChoice {
                label: format!(
                    "{}  库内 {}×{}，文件中 {}×{}。涉及 {} 个页面、{} 个版本。",
                    p.part_name,
                    m.width,
                    m.height,
                    p.width,
                    p.height,
                    affected.len(),
                    versions.len()
                ),
                can_upgrade: restore || (p.width > m.width && p.height > m.height),
                current: m.hash.clone(),
                incoming: pkg.parts[&p.part_name].clone(),
                affected,
                versions,
            });
        }
        // Never ask the user to apply competing replacements to one asset.
        let mut counts = HashMap::new();
        for choice in &choices {
            *counts.entry(choice.current.clone()).or_insert(0usize) += 1;
        }
        choices.retain(|c| counts[&c.current] == 1);
        if choices.is_empty() {
            if let Some(error) = first_error {
                // Restore is an explicit user action and must
                // report why nothing could be restored; a
                // similarity check failure just means no
                // question is asked.
                if restore {
                    return Err(error);
                }
            }
        }
        Ok(choices)
    }

    pub fn choose_pictures(&self, decisions: &[(&PictureChoice, bool)]) -> SResult<()> {
        if decisions.is_empty() {
            return Ok(());
        }
        // Verify every snapshot and build every replacement
        // package BEFORE opening the transaction, storing the
        // packages content-addressed first (the permanent-
        // compression plan pattern). A package stored inside
        // the transaction would stand unreferenced until
        // commit, inside the orphan-GC grace window; stored
        // beforehand, a rolled-back transaction leaves only a
        // blob for the GC, like every other import path.
        // Several selected pictures may share a slide and must
        // produce just one revision.
        let mut edits: HashMap<String, Vec<&PictureChoice>> = HashMap::new();
        let mut choice_rows: Vec<(String, String)> = Vec::new();
        let mut upgrades: Vec<(String, String)> = Vec::new();
        for &(choice, upgrade) in decisions {
            if upgrade && !choice.can_upgrade {
                return Err("不能降低现有图片分辨率".into());
            }
            let current = &choice.current;
            let incoming = sha256_hex(&choice.incoming);
            let plan = self.plan_original(
                current,
                MediaTier::Ppi150,
                OriginalPlanMode::Preview,
                MediaCompressOptions::AUTOMATIC,
            )?;
            let (affected, versions) = impact(&plan);
            // The page set and version set must stand as
            // confirmed. A page's content hash may legitimately
            // have moved when an earlier picture on the same
            // slide was already applied (per-picture isolation
            // in the UI applies decisions one by one); the swap
            // below still requires the exact current picture
            // bytes to be present.
            let affected_ids: Vec<&String> =
                affected.iter().map(|(page_id, _)| page_id).collect();
            let confirmed_ids: Vec<&String> =
                choice.affected.iter().map(|(page_id, _)| page_id).collect();
            if affected_ids != confirmed_ids || versions != choice.versions {
                return Err("图片引用已变化，请重新确认".into());
            }
            if upgrade {
                for page in plan.pages {
                    edits.entry(page.page_id).or_default().push(choice);
                }
                upgrades.push((current.clone(), incoming.clone()));
            }
            let (from, to) = if upgrade {
                (current.clone(), incoming)
            } else {
                (incoming, current.clone())
            };
            choice_rows.push((from, to));
        }
        // Build and store the replacement packages, still
        // outside any transaction. The page content is re-read
        // here so a same-slide picture applied moments ago is
        // preserved; the transaction re-checks the content
        // hash it is about to replace.
        struct PreparedEdit {
            page_id: String,
            expected_content: String,
            new_hash: String,
            fingerprint: String,
            text_fp: String,
            loose_fp: String,
            title: String,
            description: String,
        }
        let mut prepared: Vec<PreparedEdit> = Vec::new();
        for (id, changes) in edits {
            let (expected_content, title, description): (String, String, String) = self
                .conn
                .query_row(
                    "SELECT c.content_hash, p.title, p.description
                     FROM module_page_contents c JOIN module_pages p ON p.id=c.page_id
                     WHERE c.page_id=?1",
                    [&id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(db_err)?;
            let mut pkg = Package::load(&self.file_get(&expected_content)?)?;
            for choice in changes {
                if swap_media_parts(&mut pkg, &choice.current, &choice.incoming, "jpeg")? == 0 {
                    return Err("图片已变化，请重新确认".into());
                }
            }
            let refs = slides(&pkg)?;
            let [slide] = refs.as_slice() else {
                return Err("页面内容包异常".into());
            };
            let bytes = pkg.to_bytes()?;
            let hash = self.put_pptx(&bytes)?;
            prepared.push(PreparedEdit {
                page_id: id,
                expected_content,
                new_hash: hash,
                fingerprint: slide.fingerprint.clone(),
                text_fp: page_text_fp(&bytes),
                loose_fp: page_loose_fp(&bytes),
                title,
                description,
            });
        }
        // One transaction lands the choice rows and the page
        // updates; nothing is stored inside it.
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for (from, to) in &choice_rows {
            tx.execute("DELETE FROM media_import_choices WHERE incoming=?1", [to])
                .map_err(db_err)?;
            tx.execute(
                "INSERT OR REPLACE INTO media_import_choices(incoming,preferred) VALUES(?1,?2)",
                params![from, to],
            )
            .map_err(db_err)?;
        }
        // Choices that preferred a picture being upgraded away
        // now prefer its replacement, instead of going stale.
        for (current, incoming) in &upgrades {
            tx.execute(
                "UPDATE media_import_choices SET preferred=?2
                 WHERE preferred=?1 AND incoming NOT IN (?1, ?2)",
                params![current, incoming],
            )
            .map_err(db_err)?;
        }
        for edit in &prepared {
            let standing: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM module_page_contents
                     WHERE page_id=?1 AND content_hash=?2)",
                    params![edit.page_id, edit.expected_content],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if !standing {
                return Err("图片引用已变化，请重新确认".into());
            }
            model::ensure_page_revision_baseline(&tx, &edit.page_id).map_err(db_err)?;
            model::update_page(
                &tx,
                &edit.page_id,
                &edit.new_hash,
                &edit.title,
                &edit.description,
            )
            .map_err(db_err)?;
            model::set_page_content_full(
                &tx,
                &edit.page_id,
                &edit.new_hash,
                &edit.fingerprint,
                &edit.text_fp,
                &edit.loose_fp,
            )
            .map_err(db_err)?;
            model::record_page_revision_after_edit(&tx, &edit.page_id, "media_upgrade")
                .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)
    }
}
