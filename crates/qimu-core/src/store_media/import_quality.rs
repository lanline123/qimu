//! Image identity is separate from slide identity. Only explicit choices
//! and recorded in-place replacements can change the bytes used by import.
use super::*;
use crate::module_model as model;
use rusqlite::OptionalExtension;

impl Store {
    fn preferred_picture(&self, hash: &str) -> SResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT preferred FROM media_import_choices WHERE incoming=?1
             UNION ALL SELECT new_hash FROM (
                SELECT new_hash FROM media_inplace_log WHERE orig_hash=?1
                AND NOT EXISTS(SELECT 1 FROM media_import_choices WHERE incoming=new_hash)
                ORDER BY created_ms DESC LIMIT 1
             )
             UNION ALL SELECT orig_hash FROM media_derivatives WHERE derived_hash=?1
             LIMIT 1",
                [hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)
    }

    pub(crate) fn apply_import_quality(&self, pkg: &mut Package) -> SResult<bool> {
        let configured: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM media_inplace_log)
             OR EXISTS(SELECT 1 FROM media_import_choices) OR EXISTS(SELECT 1 FROM media_derivatives)", [], |r| r.get(0)
        ).map_err(db_err)?;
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
            let Some(target) = self.preferred_picture(&hash)? else {
                continue;
            };
            if !scanned {
                self.scan_media()?;
                scanned = true;
            }
            // A preference never resurrects an orphan or a historical blob.
            let live: bool = self
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM fragment_media f JOIN module_page_contents c
                 ON f.fragment_hash=c.content_hash WHERE f.media_hash=?1)",
                    [&target],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if !live {
                continue;
            }
            let replacement = self.media_part_bytes(&target)?;
            if sha256_hex(&replacement) != target
                || media_format(name, &replacement) != media_format(name, bytes)
            {
                return Err("图片内容已变化，请重新扫描媒体后导入".into());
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
        for hash in hashes {
            let Ok(bytes) = self.file_get(&hash) else {
                continue;
            };
            let Ok(mut fragment) = Package::load(&bytes) else {
                continue;
            };
            let Ok(parts) = crate::pptx::slide_parts(&fragment) else {
                continue;
            };
            let [(part, _)] = parts.as_slice() else {
                continue;
            };
            let slots = image_slots(&fragment, part);
            let key = shape(&mut fragment, part, &slots);
            self.conn
                .execute(
                    "INSERT OR IGNORE INTO media_slide_shapes VALUES(?1,?2)",
                    params![hash, key],
                )
                .map_err(db_err)?;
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
                .prepare("SELECT fragment_hash FROM media_slide_shapes WHERE shape=?1")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([key], |r| r.get::<_, String>(0))
                .map_err(db_err)?;
            for row in rows {
                let Ok(bytes) = self.file_get(&row.map_err(db_err)?) else {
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
            let recorded = self.preferred_picture(&p.hash)?;
            if restore {
                let Some(ref hash) = recorded else { continue };
                let exact: bool = self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM media_inplace_log WHERE orig_hash=?1 AND new_hash=?2)",
                    params![p.hash, hash], |r| r.get(0)
                ).map_err(db_err)?;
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
                for key in matches {
                    let Some(&m) = live.get(key.as_str()) else {
                        continue;
                    };
                    if m.format != "jpeg"
                        || m.inplace.is_some()
                        || (m.width * p.height - m.height * p.width).abs() > m.width.max(p.width)
                    {
                        continue;
                    }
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
                Err(_) if !restore => continue,
                Err(e) => return Err(e),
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
        Ok(choices)
    }

    pub fn choose_pictures(&self, decisions: &[(&PictureChoice, bool)]) -> SResult<()> {
        if decisions.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        // Verify every snapshot before modifying any of them. Several selected
        // pictures may share a slide and must produce just one revision.
        let mut edits = HashMap::new();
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
            if affected != choice.affected || versions != choice.versions {
                return Err("图片引用已变化，请重新确认".into());
            }
            if upgrade {
                for page in plan.pages {
                    let (_, changes) = edits
                        .entry(page.page_id.clone())
                        .or_insert_with(|| (page, Vec::new()));
                    changes.push(choice);
                }
            }
            let (from, to) = if upgrade {
                (current, &incoming)
            } else {
                (&incoming, current)
            };
            tx.execute("DELETE FROM media_import_choices WHERE incoming=?1", [to])
                .map_err(db_err)?;
            tx.execute(
                "INSERT OR REPLACE INTO media_import_choices(incoming,preferred) VALUES(?1,?2)",
                params![from, to],
            )
            .map_err(db_err)?;
        }
        for (id, (page, changes)) in edits {
            let mut pkg = Package::load(&self.file_get(&page.content_hash)?)?;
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
            model::ensure_page_revision_baseline(&tx, &id).map_err(db_err)?;
            model::update_page(&tx, &id, &hash, &page.title, &page.description).map_err(db_err)?;
            model::set_page_content_full(
                &tx,
                &id,
                &hash,
                &slide.fingerprint,
                &page_text_fp(&bytes),
                &page_loose_fp(&bytes),
            )
            .map_err(db_err)?;
            model::record_page_revision_after_edit(&tx, &id, "media_upgrade").map_err(db_err)?;
        }
        tx.commit().map_err(db_err)
    }
}
