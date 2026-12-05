//! Page-side storage, split out of `store.rs` along its section
//! banners (structure audit 2026-12-01): the content-hash file
//! store, page entities, fingerprint page merges and pending
//! (lazy) imports. Every item is an `impl Store` block; the move
//! is byte-equivalent and no call site changes.

use crate::auth::{new_id, now_ms};
use crate::pptx::Package;
use crate::store::*;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

/// How far apart two thumbnail perceptual hashes may be and
/// still count as the same picture (fingerprint dedup,
/// suspected duplicates): 6 of 64 dHash bits — near enough
/// that a re-render or a recompressed image stays inside,
/// far enough that merely similar layouts stay out. The
/// wording guard and the aspect gate in
/// `suspected_duplicate_pairs` do the rest of the filtering.
const PHASH_MAX_DISTANCE: u32 = 6;

impl Store {
    // ---------- file store ----------

    pub fn file_put(&self, bytes: &[u8]) -> SResult<String> {
        let mut h = Sha256::new();
        h.update(bytes);
        let hash = format!("{:x}", h.finalize());
        // The write itself goes through the instance's blob
        // backend (object-storage design, 2026-12-04); under
        // the local backend this is the pre-abstraction
        // behavior byte-for-byte — exists short-circuit,
        // then the crash-safe write inside the backend.
        let blob = self.blob();
        if !blob.exists(&hash)? {
            blob.put(&hash, bytes)?;
        }
        Ok(hash)
    }

    pub fn file_get(&self, hash: &str) -> SResult<Vec<u8>> {
        self.blob().get(hash)
    }

    pub fn file_path(&self, hash: &str) -> PathBuf {
        let sub = if hash.len() >= 2 { &hash[..2] } else { "00" };
        self.root
            .join("files")
            .join(sub)
            .join(format!("{hash}.bin"))
    }

    // ---------- page entities ----------

    /// Register a page entity from its single-page package bytes.
    /// Identity derives from the content fingerprint: if the page
    /// already exists, the existing record is returned and the new
    /// bytes are NOT stored (first registration is canonical — a
    /// same-fingerprint package is the same page). Otherwise the
    /// package goes into the file store and the row is created.
    pub fn register_page(
        &self,
        fp: &str,
        title: &str,
        desc: &str,
        single: &[u8],
    ) -> SResult<PageRec> {
        let id = page_id_for_fp(fp);
        if let Some(rec) = self.get_page(&id)? {
            // Alias-followed hit (phase 2): this fingerprint
            // was merged into a winner by hand — return the
            // winner and never resurrect the loser row.
            if rec.id != id {
                return Ok(rec);
            }
            // The same page registered again: backfill the
            // phase-3 hint signals on rows that predate the
            // columns (design §6 — an empty signal simply
            // stays out of suspected pairing until then).
            let (tfp, lfp): (String, String) = self
                .conn
                .query_row(
                    "SELECT text_fp, loose_fp FROM pages WHERE id=?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap_or_default();
            if tfp.is_empty() {
                let t = page_text_fp(single);
                if !t.is_empty() {
                    self.conn
                        .execute("UPDATE pages SET text_fp=?2 WHERE id=?1", params![id, t])
                        .map_err(db_err)?;
                }
            }
            if lfp.is_empty() {
                let l = page_loose_fp(single);
                if !l.is_empty() {
                    self.conn
                        .execute("UPDATE pages SET loose_fp=?2 WHERE id=?1", params![id, l])
                        .map_err(db_err)?;
                }
            }
            return Ok(rec);
        }
        let hash = self.file_put(single)?;
        let text_fp = page_text_fp(single);
        let loose_fp = page_loose_fp(single);
        self.conn
            .execute(
                "INSERT OR IGNORE INTO pages(id, fp, hash, title, desc, text_fp, loose_fp, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![id, fp, hash, title, desc, text_fp, loose_fp, now_ms()],
            )
            .map_err(db_err)?;
        self.get_page(&id)?
            .ok_or_else(|| "页实体登记失败".to_string())
    }

    /// Register a fresh page entity for an explicit import. Unlike
    /// register_page, this path never reuses an existing page by
    /// fingerprint: importing the same deck twice creates distinct page
    /// entities, while ordinary module drag/drop continues to share ids.
    pub fn register_page_unique(
        &self,
        fp: &str,
        title: &str,
        desc: &str,
        single: &[u8],
    ) -> SResult<PageRec> {
        let id = crate::auth::new_id("page");
        let hash = self.file_put(single)?;
        let text_fp = page_text_fp(single);
        let loose_fp = page_loose_fp(single);
        self.conn.execute(
            "INSERT INTO pages(id,fp,hash,title,desc,text_fp,loose_fp,created_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![id,fp,hash,title,desc,text_fp,loose_fp,now_ms()],
        ).map_err(db_err)?;
        self.get_page(&id)?.ok_or_else(|| "新页面实体登记失败".to_string())
    }

    /// Read a page entity, following a merge alias (phase 2,
    /// design §5.2): a merged-away page id resolves to its
    /// winner's record, so every consumer that reads pages
    /// through here — version page resolution above all —
    /// sees the surviving page without knowing a merge
    /// happened. Aliases never chain (merge re-points them),
    /// so one hop always lands on a live row.
    pub fn get_page(&self, id: &str) -> SResult<Option<PageRec>> {
        if let Some(rec) = self.get_page_row(id)? {
            return Ok(Some(rec));
        }
        match self.page_alias_target(id)? {
            Some(winner) => self.get_page_row(&winner),
            None => Ok(None),
        }
    }

    /// The page row exactly as stored, with no alias
    /// following: the merge machinery's own read (a loser
    /// must still be a live row to be mergeable at all).
    fn get_page_row(&self, id: &str) -> SResult<Option<PageRec>> {
        self.conn
            .query_row(
                "SELECT id, fp, hash, title, desc FROM pages WHERE id=?1",
                params![id],
                |r| {
                    Ok(PageRec {
                        id: r.get(0)?,
                        fp: r.get(1)?,
                        hash: r.get(2)?,
                        title: r.get(3)?,
                        desc: r.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)
    }

    /// The winner a merged-away page id now resolves to, if
    /// it was merged (design §5.2's `get_page_aliased`).
    pub fn page_alias_target(&self, id: &str) -> SResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT winner_id FROM page_aliases WHERE loser_id=?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)
    }

    /// The single-page package bytes of one of a version's pages,
    /// resolved through the page entity the version references.
    pub fn version_page_package(&self, version: &VersionRec, pos: usize) -> SResult<Package> {
        let info = version
            .pages
            .get(pos)
            .ok_or_else(|| "页位越界".to_string())?;
        if !info.id.is_empty() {
            if let Some(rec) = self.get_page(&info.id)? {
                let bytes = self.file_get(&rec.hash)?;
                return Package::load(&bytes);
            }
        }
        // Legacy fallback: a version whose pages carry no entity
        // ids (migration could not split its fragment) still reads
        // through its stored fragment.
        let bytes = self.file_get(&version.fragment_hash)?;
        let pkg = Package::load(&bytes)?;
        let singles = crate::pptx::split(&pkg)?;
        singles
            .into_iter()
            .nth(pos)
            .ok_or_else(|| "页位越界".to_string())
    }

    /// All of a version's pages as single-page packages, in the
    /// version's reference order — the page-level resolution every
    /// export/assembly path consumes. Falls back to splitting the
    /// stored fragment when any page lacks a resolvable entity.
    pub fn version_page_packages(&self, version: &VersionRec) -> SResult<Vec<Package>> {
        let entity_backed = !version.pages.is_empty()
            && version
                .pages
                .iter()
                .all(|p| !p.id.is_empty());
        if entity_backed {
            let mut out = Vec::with_capacity(version.pages.len());
            for pos in 0..version.pages.len() {
                match self.version_page_package(version, pos) {
                    Ok(pkg) => out.push(pkg),
                    Err(_) => return self.version_page_packages_legacy(version),
                }
            }
            return Ok(out);
        }
        self.version_page_packages_legacy(version)
    }

    /// The version row and its page packages under ONE
    /// deferred read transaction (106 freeze fix, 2026-12-02):
    /// the snapshot the client's locked assembly used to
    /// inherit from the process Mutex, taken from SQLite
    /// itself so the pair can run on an independent read-only
    /// connection (`Store::open_readonly`). A concurrent
    /// commit — this process's lazy-split worker adopting a
    /// wrapper version's fragment hash, another client's
    /// edit — lands wholly before or wholly after the pair,
    /// never between the row read and the package reads; the
    /// package reads consume the fetched row's own reference
    /// sequence, page entities are immutable, and their files
    /// are content-addressed on disk (written before any
    /// referencing row commits), so the snapshot pair is the
    /// whole consistency story.
    ///
    /// The `get_version` error -> `Ok(None)` mapping is the
    /// assembly callers' standing convention ("not in this
    /// library" — the caller falls back to the REST fragment);
    /// a package-read error stays an error.
    pub fn version_snapshot(
        &self,
        version_id: &str,
    ) -> SResult<Option<(VersionRec, Vec<Package>)>> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let version = match self.get_version(version_id) {
            Ok(v) => v,
            Err(_) => return Ok(None),
        };
        let packages = self.version_page_packages(&version)?;
        // Pure read: dropping the transaction ends the
        // snapshot (a read transaction's rollback writes
        // nothing).
        drop(tx);
        Ok(Some((version, packages)))
    }

    fn version_page_packages_legacy(&self, version: &VersionRec) -> SResult<Vec<Package>> {
        // A lazy-import wrapper whose page has not been split
        // yet carries no fragment (see
        // `insert_pending_version_from_pages`): name that cause
        // here instead of surfacing a missing-file error for the
        // empty hash (audit N8's intent, enforced at the door).
        if version.fragment_hash.is_empty() {
            return Err("版本尚无片段字节（页面未拆分完成），无法组包".into());
        }
        let bytes = self.file_get(&version.fragment_hash)?;
        let pkg = Package::load(&bytes)?;
        crate::pptx::split(&pkg)
    }

    /// The version's fragment PPTX bytes. For entity-backed
    /// versions this is the stored materialization of exactly the
    /// fragment the version was inserted from (versions are
    /// immutable, so the materialization cannot drift from the
    /// reference sequence); consumers that need pages rather than
    /// the whole fragment should prefer `version_page_packages`.
    pub fn version_fragment_bytes(&self, version: &VersionRec) -> SResult<Vec<u8>> {
        // The submission byte chain's door (audit N8): a
        // not-yet-split lazy wrapper has no fragment to ship —
        // refuse here with the cause named rather than letting
        // an empty hash fail far away as a missing file.
        if version.fragment_hash.is_empty() {
            return Err("版本尚无片段字节（页面未拆分完成），无法组包".into());
        }
        self.file_get(&version.fragment_hash)
    }

    /// Point a version at a stored fragment after the fact. The
    /// lazy import inserts a wrapper version with no fragment at
    /// open time (the page is not split yet); when the page's
    /// split lands, its version adopts the page entity's package
    /// — the same content-addressed file `register_page` stored —
    /// and from then on the wrapper is indistinguishable from a
    /// staged import's stage-1 version.
    pub fn set_version_fragment_hash(&self, version_id: &str, hash: &str) -> SResult<()> {
        self.conn
            .execute(
                "UPDATE versions SET fragment_hash=?2 WHERE id=?1",
                params![version_id, hash],
            )
            .map_err(db_err)?;
        Ok(())
    }

    // ---------- page entity merge (fingerprint phase 2) ----------

    /// Every version slot referencing this page: the scan
    /// behind reference counting, container listing, pin
    /// guarding and thumbnail sourcing for the merge surface.
    /// A LIKE prefilter narrows candidates; membership is
    /// verified on the parsed page sequence, so a page id
    /// appearing inside another field never counts.
    fn page_ref_slots(&self, page_id: &str) -> SResult<Vec<PageRefSlot>> {
        let pat = format!("%\"id\":\"{page_id}\"%");
        let mut stmt = self
            .conn
            .prepare(
                "SELECT v.id, v.page_count, v.pages_json, u.id, u.name, u.group_id \
                 FROM versions v \
                 JOIN renditions r ON r.id = v.rendition_id \
                 JOIN units u ON u.id = r.unit_id \
                 WHERE v.pages_json LIKE ?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![pat], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (version_id, page_count, pages_json, unit_id, unit_name, unit_group_id) =
                row.map_err(db_err)?;
            let pages: Vec<PageInfo> = serde_json::from_str(&pages_json).unwrap_or_default();
            let mut first_pos: Option<usize> = None;
            let mut occurrences: i64 = 0;
            for (pos, p) in pages.iter().enumerate() {
                if p.id == page_id {
                    if first_pos.is_none() {
                        first_pos = Some(pos);
                    }
                    occurrences += 1;
                }
            }
            if let Some(first_pos) = first_pos {
                out.push(PageRefSlot {
                    version_id,
                    page_count,
                    first_pos,
                    occurrences,
                    unit_id,
                    unit_name,
                    unit_group_id,
                });
            }
        }
        Ok(out)
    }

    /// Every live container of this page, classified and
    /// priority-ordered for the paste-dedup guard and its
    /// message jump (paste dedup, user rulings 2026-12-02).
    /// This is the ONE classification the paste check and the
    /// message click share — both read their target from
    /// here, never from a second implementation.
    ///
    /// The scan is `page_ref_slots` widened with the version's
    /// own row (status / semver / rendition) and the unit's
    /// folder, minus anything behind the trash overlay: a
    /// trashed unit contributes nothing, and neither does a
    /// trashed version of a live unit (the overlay hides it
    /// exactly like `list_versions` does). A page whose
    /// references all sit in the trash returns an empty vec —
    /// from the user's side it is not in the library.
    ///
    /// Order (the multi-container priority, user ruling
    /// 2026-12-02): class A first — a single-page wrapper
    /// unit before other in-use containers, then the earliest
    /// registered unit; then class B by newest version
    /// (created_ms descending, semver parts as tiebreak).
    /// Index 0 is the target `page_duplicate_target` returns.
    pub fn page_containers(&self, page_id: &str) -> SResult<Vec<PageContainer>> {
        let pat = format!("%\"id\":\"{page_id}\"%");
        let mut stmt = self
            .conn
            .prepare(
                "SELECT v.id, v.rendition_id, v.semver, v.status, v.major, v.minor, v.patch, v.page_count, v.pages_json, v.created_ms, r.lang, u.id, u.name, u.folder_id, u.group_id, u.created_ms \
                 FROM versions v \
                 JOIN renditions r ON r.id = v.rendition_id \
                 JOIN units u ON u.id = r.unit_id \
                 WHERE v.pages_json LIKE ?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![pat], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, i64>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, String>(11)?,
                    r.get::<_, String>(12)?,
                    r.get::<_, Option<String>>(13)?,
                    r.get::<_, String>(14)?,
                    r.get::<_, i64>(15)?,
                ))
            })
            .map_err(db_err)?;
        // One raw slot, kept whole until after the sort: the
        // B-order tiebreak needs the semver parts and the
        // A-order needs the unit's registration time, neither
        // of which the public row carries.
        struct Raw {
            version_id: String,
            rendition_id: String,
            semver: String,
            status: String,
            major: i64,
            minor: i64,
            patch: i64,
            page_count: i64,
            first_pos: usize,
            occurrences: i64,
            version_created_ms: i64,
            rendition_lang: String,
            unit_id: String,
            unit_name: String,
            unit_folder_id: Option<String>,
            unit_group_id: String,
            unit_created_ms: i64,
        }
        let trashed_units = self.trashed_ids("unit")?;
        let trashed_versions = self.trashed_ids("version")?;
        let mut raws: Vec<Raw> = Vec::new();
        for row in rows {
            let (
                version_id,
                rendition_id,
                semver,
                status,
                major,
                minor,
                patch,
                page_count,
                pages_json,
                version_created_ms,
                rendition_lang,
                unit_id,
                unit_name,
                unit_folder_id,
                unit_group_id,
                unit_created_ms,
            ) = row.map_err(db_err)?;
            if trashed_units.contains(&unit_id) || trashed_versions.contains(&version_id) {
                continue;
            }
            let pages: Vec<PageInfo> = serde_json::from_str(&pages_json).unwrap_or_default();
            let mut first_pos: Option<usize> = None;
            let mut occurrences: i64 = 0;
            for (pos, p) in pages.iter().enumerate() {
                if p.id == page_id {
                    if first_pos.is_none() {
                        first_pos = Some(pos);
                    }
                    occurrences += 1;
                }
            }
            if let Some(first_pos) = first_pos {
                raws.push(Raw {
                    version_id,
                    rendition_id,
                    semver,
                    status,
                    major,
                    minor,
                    patch,
                    page_count,
                    first_pos,
                    occurrences,
                    version_created_ms,
                    rendition_lang,
                    unit_id,
                    unit_name,
                    unit_folder_id,
                    unit_group_id,
                    unit_created_ms,
                });
            }
        }
        // The in-use and working version of each touched line,
        // resolved once per (unit, rendition): the in-use
        // version is the three-key derivation
        // (`line_using_version`, user ruling 2026-12-03 —
        // language priority, then the use_sel marker within
        // that language only, then the highest published
        // number). It replaces this scan's former rule
        // (marker wins outright, else the latest version,
        // numbered drafts included): a draft-only line now
        // has NO in-use container here, matching the display
        // faces, where the in-use version is always a
        // published one.
        let mut lines: Vec<(String, String)> = Vec::new();
        for r in &raws {
            let key = (r.unit_id.clone(), r.rendition_id.clone());
            if !lines.contains(&key) {
                lines.push(key);
            }
        }
        let mut use_of: std::collections::HashMap<(String, String), Option<String>> =
            std::collections::HashMap::new();
        let mut working_of: std::collections::HashMap<(String, String), Option<String>> =
            std::collections::HashMap::new();
        for (unit_id, rendition_id) in &lines {
            let key = (unit_id.clone(), rendition_id.clone());
            let use_id = self
                .line_using_version(unit_id, rendition_id)?
                .map(|v| v.id);
            use_of.insert(key.clone(), use_id);
            working_of.insert(key, self.working_version(rendition_id)?.map(|v| v.id));
        }
        let mut keyed: Vec<(PageContainer, i64, (i64, i64, i64))> = raws
            .into_iter()
            .map(|r| {
                let key = (r.unit_id.clone(), r.rendition_id.clone());
                let is_use =
                    use_of.get(&key).and_then(|u| u.as_deref()) == Some(r.version_id.as_str());
                let is_working =
                    working_of.get(&key).and_then(|w| w.as_deref()) == Some(r.version_id.as_str());
                let container = PageContainer {
                    unit_id: r.unit_id,
                    unit_name: r.unit_name,
                    unit_folder_id: r.unit_folder_id,
                    unit_group_id: r.unit_group_id,
                    rendition_id: r.rendition_id,
                    rendition_lang: r.rendition_lang,
                    version_id: r.version_id,
                    version_status: r.status,
                    version_semver: r.semver,
                    version_created_ms: r.version_created_ms,
                    page_count: r.page_count,
                    first_pos: r.first_pos,
                    occurrences: r.occurrences,
                    is_use_version: is_use,
                    is_working,
                    class: if is_use {
                        PageDupClass::A
                    } else {
                        PageDupClass::B
                    },
                };
                (container, r.unit_created_ms, (r.major, r.minor, r.patch))
            })
            .collect();
        keyed.sort_by(|a, b| {
            let class_rank = |c: &PageContainer| match c.class {
                PageDupClass::A => 0,
                PageDupClass::B => 1,
            };
            let (ca, ua, sa) = (&a.0, a.1, a.2);
            let (cb, ub, sb) = (&b.0, b.1, b.2);
            class_rank(ca).cmp(&class_rank(cb)).then_with(|| {
                if ca.class == PageDupClass::A {
                    let wrap = |c: &PageContainer| if c.page_count == 1 { 0 } else { 1 };
                    wrap(ca)
                        .cmp(&wrap(cb))
                        .then(ua.cmp(&ub))
                        .then(ca.unit_id.cmp(&cb.unit_id))
                        .then(ca.rendition_id.cmp(&cb.rendition_id))
                } else {
                    cb.version_created_ms
                        .cmp(&ca.version_created_ms)
                        .then(sb.cmp(&sa))
                        .then(ca.version_id.cmp(&cb.version_id))
                }
            })
        });
        Ok(keyed.into_iter().map(|(c, _, _)| c).collect())
    }

    /// The preferred jump target for a duplicated page: the
    /// first of `page_containers`' priority order, or `None`
    /// when the page has no live container (not a duplicate).
    pub fn page_duplicate_target(&self, page_id: &str) -> SResult<Option<PageContainer>> {
        Ok(self.page_containers(page_id)?.into_iter().next())
    }

    /// Thumbnail source for a page from its reference slots:
    /// a single-page version (its wrapper unit) when one
    /// exists, else the first referencing version. The unit
    /// rides along only in the wrapper case.
    fn thumb_source(slots: &[PageRefSlot]) -> (String, i64, Option<String>, String) {
        if let Some(s) = slots.iter().find(|s| s.page_count == 1) {
            return (
                s.version_id.clone(),
                s.first_pos as i64,
                Some(s.unit_id.clone()),
                s.unit_name.clone(),
            );
        }
        if let Some(s) = slots.first() {
            return (
                s.version_id.clone(),
                s.first_pos as i64,
                None,
                String::new(),
            );
        }
        (String::new(), 0, None, String::new())
    }

    /// The distinct group ids of units containing this page
    /// (the server's capability check for page merges). The
    /// scan runs on the id as stored in version rows — a
    /// merged-away page's references still carry its own id
    /// (versions are never rewritten), so resolving the
    /// alias first would miss exactly its containers.
    pub fn page_container_groups(&self, page_id: &str) -> SResult<Vec<String>> {
        let slots = self.page_ref_slots(page_id)?;
        let mut out: Vec<String> = Vec::new();
        for s in &slots {
            if !out.contains(&s.unit_group_id) {
                out.push(s.unit_group_id.clone());
            }
        }
        Ok(out)
    }

    /// The live-showroom pin guard (design §5.4, same posture
    /// as the single-page merge-in guard): the title of the
    /// first live showroom whose pinned version references
    /// any of these pages, if one does. Merging would
    /// retroactively change what a published showroom plays
    /// at that slot, so it is refused outright.
    fn page_pinned_by(&self, page_ids: &[&str]) -> SResult<Option<String>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT p.version_id, s.title FROM showroom_pins p \
                 JOIN showroom s ON s.id = p.showroom_id WHERE s.state = 'live'",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_err)?;
        for row in rows {
            let (version_id, title) = row.map_err(db_err)?;
            if let Ok(v) = self.get_version(&version_id) {
                if v.pages.iter().any(|p| page_ids.contains(&p.id.as_str())) {
                    return Ok(Some(title));
                }
            }
        }
        Ok(None)
    }

    fn page_merge_side(&self, rec: &PageRec) -> SResult<PageMergeSide> {
        let created_ms: i64 = self
            .conn
            .query_row(
                "SELECT created_ms FROM pages WHERE id=?1",
                params![rec.id],
                |r| r.get(0),
            )
            .unwrap_or_default();
        let slots = self.page_ref_slots(&rec.id)?;
        let ref_count: i64 = slots.iter().map(|s| s.occurrences).sum();
        let mut containers: Vec<String> = Vec::new();
        for s in &slots {
            if !containers.contains(&s.unit_name) {
                containers.push(s.unit_name.clone());
            }
        }
        containers.truncate(3);
        let (thumb_version_id, thumb_pos, unit_id, unit_name) = Self::thumb_source(&slots);
        Ok(PageMergeSide {
            page: rec.clone(),
            created_ms,
            ref_count,
            containers,
            thumb_version_id,
            thumb_pos,
            unit_id,
            unit_name,
        })
    }

    /// The merge confirmation's data (design §5.5). Both ids
    /// resolve through aliases first — pointing at an
    /// already-merged page means pointing at its winner, and
    /// two ids resolving to the same page are refused here
    /// with the reason the dialog would have shown.
    pub fn page_merge_preview(&self, a_id: &str, b_id: &str) -> SResult<PageMergePreview> {
        let a_rec = self
            .get_page(a_id)?
            .ok_or_else(|| "页面不存在".to_string())?;
        let b_rec = self
            .get_page(b_id)?
            .ok_or_else(|| "页面不存在".to_string())?;
        if a_rec.id == b_rec.id {
            return Err("这两页已是同一页".into());
        }
        let a = self.page_merge_side(&a_rec)?;
        let b = self.page_merge_side(&b_rec)?;
        // Default winner (design §5.5): the more-referenced
        // page; ties go to the earlier registration (a legacy
        // created_ms of 0 predates the column, so it counts
        // as earliest); a full tie keeps the first page.
        let default_winner = if a.ref_count != b.ref_count {
            if a.ref_count > b.ref_count {
                a.page.id.clone()
            } else {
                b.page.id.clone()
            }
        } else if a.created_ms != b.created_ms {
            if a.created_ms < b.created_ms {
                a.page.id.clone()
            } else {
                b.page.id.clone()
            }
        } else {
            a.page.id.clone()
        };
        let pinned_by = self.page_pinned_by(&[&a_rec.id, &b_rec.id])?;
        Ok(PageMergePreview {
            a,
            b,
            default_winner,
            pinned_by,
        })
    }

    /// Merge two page entities into one (design §5): the
    /// winner keeps its id, fingerprint and package as the
    /// canonical page; the loser is NOT deleted — its record
    /// moves into the winner's variant list, an alias row
    /// points its id at the winner, and every stored
    /// reference (version page sequences above all) resolves
    /// to the winner from now on without a single version
    /// row being rewritten. Variants the loser itself had
    /// collected move over with it, and aliases that pointed
    /// at the loser are re-pointed at the winner, so aliases
    /// never chain. One transaction.
    pub fn merge_pages(&self, winner_id: &str, loser_id: &str, author: &str) -> SResult<PageRec> {
        if winner_id == loser_id {
            return Err("这两页已是同一页".into());
        }
        let winner = self
            .get_page_row(winner_id)?
            .ok_or_else(|| "主页面不存在".to_string())?;
        let loser = self
            .get_page_row(loser_id)?
            .ok_or_else(|| "被并页不存在或已被合并".to_string())?;
        if winner.fp == loser.fp {
            return Err("这两页已是同一页".into());
        }
        if let Some(title) = self.page_pinned_by(&[winner_id, loser_id])? {
            return Err(format!(
                "该页正被演示《{title}》钉为正式版引用，请先更新该演示或将其下架"
            ));
        }
        let origin = self
            .page_ref_slots(loser_id)?
            .first()
            .map(|s| s.unit_name.clone())
            .unwrap_or_default();
        let (loser_text_fp, loser_loose_fp, loser_created_ms): (String, String, i64) = self
            .conn
            .query_row(
                "SELECT text_fp, loose_fp, created_ms FROM pages WHERE id=?1",
                params![loser_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(db_err)?;
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        // The loser's own variants move under the winner, and
        // aliases that named the loser as their winner are
        // re-pointed — the no-chain invariant is maintained
        // by construction, not by reader-side walking.
        tx.execute(
            "UPDATE page_variants SET page_id=?2 WHERE page_id=?1",
            params![loser_id, winner_id],
        )
        .map_err(db_err)?;
        tx.execute(
            "UPDATE page_aliases SET winner_id=?2 WHERE winner_id=?1",
            params![loser_id, winner_id],
        )
        .map_err(db_err)?;
        tx.execute(
            "INSERT INTO page_variants(id, page_id, fp, hash, title, desc, origin, created_ms, text_fp, loose_fp, orig_created_ms) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                new_id("pgv"),
                winner_id,
                loser.fp,
                loser.hash,
                loser.title,
                loser.desc,
                origin,
                now_ms(),
                loser_text_fp,
                loser_loose_fp,
                loser_created_ms
            ],
        )
        .map_err(db_err)?;
        tx.execute(
            "INSERT INTO page_aliases(loser_id, winner_id, author, created_ms, note) VALUES(?1,?2,?3,?4,'')",
            params![loser_id, winner_id, author, now_ms()],
        )
        .map_err(db_err)?;
        tx.execute("DELETE FROM pages WHERE id=?1", params![loser_id])
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(winner)
    }

    /// Undo a page merge (design §5.6): drop the alias row
    /// and move the loser's variant row back into `pages`
    /// verbatim. No version row was ever rewritten, so this
    /// is a pure rollback with no staleness guard — it stays
    /// available until the winner itself is merged away (the
    /// outer merge must be undone first, which the client's
    /// undo stack order already guarantees).
    pub fn undo_page_merge(&self, loser_id: &str) -> SResult<PageRec> {
        let winner_id = self
            .page_alias_target(loser_id)?
            .ok_or_else(|| "该页没有合并记录，无法还原".to_string())?;
        if self.get_page_row(&winner_id)?.is_none() {
            return Err("主页面已被合并，请先撤销外层合并".into());
        }
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, fp, hash, title, desc, text_fp, loose_fp, orig_created_ms \
                 FROM page_variants WHERE page_id=?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![winner_id], |r| {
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
            .map_err(db_err)?;
        let mut found: Option<(String, String, String, String, String, String, String, i64)> =
            None;
        for row in rows {
            let v = row.map_err(db_err)?;
            if page_id_for_fp(&v.1) == loser_id {
                found = Some(v);
                break;
            }
        }
        let (variant_id, fp, hash, title, desc, text_fp, loose_fp, orig_created_ms) =
            found.ok_or_else(|| "被并页的历史版本记录缺失，无法还原".to_string())?;
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        tx.execute(
            "INSERT INTO pages(id, fp, hash, title, desc, text_fp, loose_fp, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![loser_id, fp, hash, title, desc, text_fp, loose_fp, orig_created_ms],
        )
        .map_err(db_err)?;
        tx.execute("DELETE FROM page_variants WHERE id=?1", params![variant_id])
            .map_err(db_err)?;
        tx.execute(
            "DELETE FROM page_aliases WHERE loser_id=?1",
            params![loser_id],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        self.get_page_row(loser_id)?
            .ok_or_else(|| "还原页面失败".to_string())
    }

    /// A page's historical variants (design §5.5's page
    /// detail section): records merged into it, oldest
    /// first. A merged-away id resolves to its winner first,
    /// so the section shows the same list from either side.
    pub fn list_page_variants(&self, page_id: &str) -> SResult<Vec<PageVariantRec>> {
        let winner = self
            .page_alias_target(page_id)?
            .unwrap_or_else(|| page_id.to_string());
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, fp, hash, title, desc, origin, created_ms \
                 FROM page_variants WHERE page_id=?1 ORDER BY created_ms, id",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![winner], |r| {
                let fp: String = r.get(1)?;
                Ok(PageVariantRec {
                    id: r.get(0)?,
                    page_id: winner.clone(),
                    loser_id: page_id_for_fp(&fp),
                    fp,
                    hash: r.get(2)?,
                    title: r.get(3)?,
                    desc: r.get(4)?,
                    origin: r.get(5)?,
                    created_ms: r.get(6)?,
                })
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    fn page_brief(&self, rec: &PageRec) -> SResult<PageBrief> {
        let slots = self.page_ref_slots(&rec.id)?;
        let (thumb_version_id, thumb_pos, unit_id, unit_name) = Self::thumb_source(&slots);
        Ok(PageBrief {
            page_id: rec.id.clone(),
            title: rec.title.clone(),
            desc: rec.desc.clone(),
            thumb_version_id,
            thumb_pos,
            unit_id,
            unit_name,
        })
    }

    /// Stock backfill of the pages' loose hint signals
    /// (fingerprint dedup, suspected duplicates): rows whose
    /// text or loose fingerprint is still empty — registered
    /// before the columns existed — get both recomputed from
    /// their stored packages. Runs at Store::open with the
    /// seq_fp backfill's best-effort posture: a page whose
    /// package cannot be read keeps its empty signals and
    /// stays out of pairing. The thumbnail perceptual hash is
    /// NOT backfilled here — it needs a render, not a package
    /// read; it arrives through the client's thumbnail
    /// warm-up instead (see `fill_page_thumb_phash`).
    pub fn backfill_page_loose_signals(&self) -> SResult<()> {
        let rows: Vec<(String, String, bool, bool)> = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, hash, text_fp, loose_fp FROM pages \
                     WHERE text_fp = '' OR loose_fp = ''",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(db_err)?;
            let mut v = Vec::new();
            for row in rows {
                let (id, hash, t, l) = row.map_err(db_err)?;
                v.push((id, hash, t.is_empty(), l.is_empty()));
            }
            v
        };
        for (id, hash, need_text, need_loose) in &rows {
            let Ok(bytes) = self.file_get(hash) else {
                continue;
            };
            if *need_text {
                let t = page_text_fp(&bytes);
                if !t.is_empty() {
                    self.conn
                        .execute("UPDATE pages SET text_fp=?2 WHERE id=?1", params![id, t])
                        .map_err(db_err)?;
                }
            }
            if *need_loose {
                let l = page_loose_fp(&bytes);
                if !l.is_empty() {
                    self.conn
                        .execute("UPDATE pages SET loose_fp=?2 WHERE id=?1", params![id, l])
                        .map_err(db_err)?;
                }
            }
        }
        Ok(())
    }

    /// Record a page's thumbnail perceptual hash (fingerprint
    /// dedup, suspected duplicates): computed by the render
    /// layer when the page's thumbnail is rendered and
    /// reported back here. First writer wins — the hash is a
    /// hint signal, and letting every re-render overwrite it
    /// would churn the pairing set whenever the renderer
    /// changes; a page that already has one keeps it. A
    /// malformed hash is refused (returns false, stores
    /// nothing). Returns whether the hash was stored.
    pub fn fill_page_thumb_phash(&self, page_id: &str, phash: &str) -> SResult<bool> {
        if phash_distance(phash, phash) != Some(0) {
            return Ok(false);
        }
        let n = self
            .conn
            .execute(
                "UPDATE pages SET thumb_phash=?2 WHERE id=?1 AND thumb_phash=''",
                params![page_id, phash],
            )
            .map_err(db_err)?;
        Ok(n > 0)
    }

    /// Suspected same-page pairs (phase 3, design §6, signals
    /// widened): page entities with different content
    /// fingerprints and the same slide aspect ratio that
    /// share at least one loose signal —
    ///   * the same normalized text fingerprint (the same
    ///     wording, whatever the bytes did);
    ///   * the same loose fingerprint (canonical content:
    ///     the same slide modulo serialization drift, over
    ///     the same referenced content — a re-save);
    ///   * thumbnail perceptual hashes within
    ///     PHASH_MAX_DISTANCE bits, for pages whose wording
    ///     cannot speak for them (no extractable text, or
    ///     re-encoded media under the same wording).
    /// A hint only — nothing here merges or rewrites
    /// anything; the pair becomes one page only through the
    /// manual merge. Pages without any signal never pair,
    /// and neither do exact duplicates (same fp is already
    /// the same entity by definition).
    pub fn suspected_duplicate_pairs(&self) -> SResult<Vec<SuspectedPair>> {
        let mut seen: std::collections::HashSet<(String, String)> =
            std::collections::HashSet::new();
        let mut candidates: Vec<(String, String)> = Vec::new();
        // Signals 1 and 2: equality on a stored loose
        // fingerprint column (normalized text, canonical
        // content). The column names come from this fixed
        // list, never from input.
        for col in ["text_fp", "loose_fp"] {
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT a.id, b.id FROM pages a JOIN pages b \
                     ON a.{col} = b.{col} AND a.id < b.id \
                     WHERE a.{col} <> '' AND a.fp <> b.fp \
                     ORDER BY a.id, b.id LIMIT 200"
                ))
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(db_err)?;
            for row in rows {
                let (x, y) = row.map_err(db_err)?;
                if seen.insert((x.clone(), y.clone())) {
                    candidates.push((x, y));
                }
            }
        }
        // Signal 3: perceptual hashes are near, not equal,
        // so the pairing is computed in memory. The wording
        // must not contradict the match (equal text
        // fingerprints, or at least one side without
        // extractable text): same-layout different-text pages
        // are exactly the false positive this guard exists
        // for (design §2.1, candidate B).
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, fp, text_fp, thumb_phash FROM pages \
                     WHERE thumb_phash <> '' ORDER BY id",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(db_err)?;
            let mut hashed: Vec<(String, String, String, String)> = Vec::new();
            for row in rows {
                hashed.push(row.map_err(db_err)?);
            }
            for i in 0..hashed.len() {
                for j in (i + 1)..hashed.len() {
                    let (xi, xf, xt, xh) = &hashed[i];
                    let (yi, yf, yt, yh) = &hashed[j];
                    if xf == yf {
                        continue;
                    }
                    if !xt.is_empty() && !yt.is_empty() && xt != yt {
                        continue;
                    }
                    if let Some(d) = phash_distance(xh, yh) {
                        if d <= PHASH_MAX_DISTANCE
                            && seen.insert((xi.clone(), yi.clone()))
                        {
                            candidates.push((xi.clone(), yi.clone()));
                        }
                    }
                }
            }
        }
        let mut out = Vec::new();
        for (x, y) in candidates {
            let (Some(rx), Some(ry)) = (self.get_page_row(&x)?, self.get_page_row(&y)?) else {
                continue;
            };
            let (Ok(bx), Ok(by)) = (self.file_get(&rx.hash), self.file_get(&ry.hash)) else {
                continue;
            };
            let (Ok(px), Ok(py)) = (Package::load(&bx), Package::load(&by)) else {
                continue;
            };
            let (w1, h1) = crate::pptx::slide_size(&px);
            let (w2, h2) = crate::pptx::slide_size(&py);
            if w1 <= 0 || h1 <= 0 || w2 <= 0 || h2 <= 0 {
                continue;
            }
            if w1 * h2 != w2 * h1 {
                continue;
            }
            out.push(SuspectedPair {
                a: self.page_brief(&rx)?,
                b: self.page_brief(&ry)?,
            });
            if out.len() >= 50 {
                break;
            }
        }
        Ok(out)
    }

    // ---------- pending imports (lazy import) ----------

    fn row_to_pending_import(r: &rusqlite::Row) -> rusqlite::Result<PendingImportRec> {
        let sections_json: String = r.get(8)?;
        let pages_json: String = r.get(9)?;
        let blocks_json: String = r.get(10)?;
        let grouped_json: String = r.get(11)?;
        let verified: Option<i64> = r.get(12)?;
        Ok(PendingImportRec {
            id: r.get(0)?,
            filename: r.get(1)?,
            stem: r.get(2)?,
            deck_hash: r.get(3)?,
            folder_id: r.get(4)?,
            group_id: r.get(5)?,
            author: r.get(6)?,
            slide_count: r.get::<_, i64>(7)? as usize,
            sections: serde_json::from_str(&sections_json).unwrap_or_default(),
            pages: serde_json::from_str(&pages_json).unwrap_or_default(),
            blocks: if blocks_json.is_empty() {
                None
            } else {
                serde_json::from_str(&blocks_json).unwrap_or_default()
            },
            lang: None,
            grouped: serde_json::from_str(&grouped_json).unwrap_or_default(),
            verified: verified.map(|v| v != 0),
            state: r.get(13)?,
            error: r.get(14)?,
            created_ms: r.get(15)?,
            index_id: r.get(16)?,
            lease_pid: r.get(17)?,
            lease_boot: r.get(18)?,
            lease_ms: r.get(19)?,
            index_folder_id: r.get(20)?,
            per_page: r.get::<_, i64>(21)? != 0,
        })
    }

    const PENDING_IMPORT_COLS: &'static str = "id, filename, stem, deck_hash, folder_id, group_id, author, slide_count, sections_json, pages_json, blocks_json, grouped_json, verified, state, error, created_ms, index_id, lease_pid, lease_boot, lease_ms, index_folder_id, per_page";

    pub fn insert_pending_import(&self, rec: &PendingImportRec) -> SResult<()> {
        self.conn
            .execute(
                "INSERT INTO pending_imports(id, filename, stem, deck_hash, folder_id, group_id, author, slide_count, sections_json, pages_json, blocks_json, grouped_json, verified, state, error, created_ms, index_id, lease_pid, lease_boot, lease_ms, index_folder_id, per_page) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)",
                params![
                    rec.id,
                    rec.filename,
                    rec.stem,
                    rec.deck_hash,
                    rec.folder_id,
                    rec.group_id,
                    rec.author,
                    rec.slide_count as i64,
                    serde_json::to_string(&rec.sections).unwrap_or_default(),
                    serde_json::to_string(&rec.pages).unwrap_or_default(),
                    rec.blocks
                        .as_ref()
                        .map(|b| serde_json::to_string(b).unwrap_or_default())
                        .unwrap_or_default(),
                    serde_json::to_string(&rec.grouped).unwrap_or_default(),
                    rec.verified.map(|v| v as i64),
                    rec.state,
                    rec.error,
                    rec.created_ms,
                    rec.index_id,
                    rec.lease_pid,
                    rec.lease_boot,
                    rec.lease_ms,
                    rec.index_folder_id,
                    rec.per_page as i64,
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn get_pending_import(&self, id: &str) -> SResult<Option<PendingImportRec>> {
        self.conn
            .query_row(
                &format!(
                    "SELECT {} FROM pending_imports WHERE id=?1",
                    Self::PENDING_IMPORT_COLS
                ),
                params![id],
                Self::row_to_pending_import,
            )
            .optional()
            .map_err(db_err)
    }

    /// Every import still splitting (or failed mid-split),
    /// oldest first — the resume list a starting client works
    /// from.
    pub fn list_pending_imports(&self) -> SResult<Vec<PendingImportRec>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {} FROM pending_imports ORDER BY created_ms, id",
                Self::PENDING_IMPORT_COLS
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], Self::row_to_pending_import)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Rewrite a pending import's mutable state (per-page split
    /// flags, folded blocks, the deck-level verdict, lifecycle).
    pub fn update_pending_import(&self, rec: &PendingImportRec) -> SResult<()> {
        self.conn
            .execute(
                "UPDATE pending_imports SET pages_json=?2, grouped_json=?3, verified=?4, state=?5, error=?6 WHERE id=?1",
                params![
                    rec.id,
                    serde_json::to_string(&rec.pages).unwrap_or_default(),
                    serde_json::to_string(&rec.grouped).unwrap_or_default(),
                    rec.verified.map(|v| v as i64),
                    rec.state,
                    rec.error,
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Record the index a completed import built for its
    /// deck (fingerprint dedup phase 1). Written the moment
    /// the index exists — before the pending row's own
    /// completion handling deletes or rewrites the row — so a
    /// crash in between cannot build a second index on
    /// resume: the surviving row already names the first.
    pub fn set_pending_import_index_id(&self, id: &str, index_id: &str) -> SResult<()> {
        self.conn
            .execute(
                "UPDATE pending_imports SET index_id=?2 WHERE id=?1",
                params![id, index_id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn delete_pending_import(&self, id: &str) -> SResult<()> {
        self.conn
            .execute("DELETE FROM pending_imports WHERE id=?1", params![id])
            .map_err(db_err)?;
        Ok(())
    }

    /// Claim (or refresh) the split lease on one pending
    /// import for one client instance (multi-open line 2/3).
    /// The claim is ONE conditional UPDATE: it lands only
    /// when the row is unleased or its lease has gone stale
    /// (`lease_ms <= stale_before_ms`), or when the caller
    /// already holds it — in which case the same statement is
    /// the heartbeat, restamping `lease_ms` to `now_ms`.
    /// A single statement is its own transaction and SQLite
    /// serializes writers (WAL + busy_timeout), so the
    /// condition is evaluated against the row as the write
    /// lock is taken: two instances racing one deck cannot
    /// both observe it free — exactly one sees `true`.
    /// Returns whether the caller holds the lease afterwards.
    pub fn claim_pending_import(
        &self,
        id: &str,
        pid: i64,
        boot: &str,
        now_ms: i64,
        stale_before_ms: i64,
    ) -> SResult<bool> {
        let n = self
            .conn
            .execute(
                "UPDATE pending_imports SET lease_pid=?2, lease_boot=?3, lease_ms=?4 \
                 WHERE id=?1 AND (lease_ms<=?5 OR (lease_pid=?2 AND lease_boot=?3))",
                params![id, pid, boot, now_ms, stale_before_ms],
            )
            .map_err(db_err)?;
        Ok(n == 1)
    }

    /// Heartbeat every split lease this instance already
    /// holds (decks still splitting or held for the duplicate
    /// decision): restamp `lease_ms` so a live holder's decks
    /// never look expired merely because its worker went
    /// idle. Never takes a deck — rows leased to another
    /// instance or to nobody are untouched. Returns how many
    /// leases were refreshed.
    pub fn heartbeat_pending_imports(
        &self,
        pid: i64,
        boot: &str,
        now_ms: i64,
    ) -> SResult<usize> {
        let n = self
            .conn
            .execute(
                "UPDATE pending_imports SET lease_ms=?3 \
                 WHERE lease_pid=?1 AND lease_boot=?2 AND state IN ('splitting', 'dup_hold')",
                params![pid, boot, now_ms],
            )
            .map_err(db_err)?;
        Ok(n)
    }

    /// The whole-deck backing of a not-yet-split wrapper version:
    /// (deck file hash, slide index, page entity id). The client
    /// renders such a page's thumbnail straight from the deck —
    /// rendering is not "using" the page — while every other
    /// consumer only ever meets the page after its split.
    pub fn lazy_backing_for_version(
        &self,
        version_id: &str,
    ) -> SResult<Option<(String, usize, String)>> {
        for rec in self.list_pending_imports()? {
            for p in &rec.pages {
                if p.version_id == version_id && !p.split && !p.gone {
                    return Ok(Some((
                        rec.deck_hash.clone(),
                        p.index,
                        crate::store::page_id_for_fp(&p.fp),
                    )));
                }
            }
        }
        Ok(None)
    }

    /// The same backing, addressed by page entity id (the
    /// thumbnail resolver's key): (deck file hash, slide index)
    /// for a page that is still waiting for its split.
    pub fn lazy_backing_for_page(
        &self,
        page_id: &str,
    ) -> SResult<Option<(String, usize)>> {
        for rec in self.list_pending_imports()? {
            for p in &rec.pages {
                if !p.split
                    && !p.gone
                    && crate::store::page_id_for_fp(&p.fp) == page_id
                {
                    return Ok(Some((rec.deck_hash.clone(), p.index)));
                }
            }
        }
        Ok(None)
    }

    /// Page entity-ization migration (Store::open): versions
    /// written before page entities carry PageInfo rows without
    /// ids. For each such version, split its stored fragment,
    /// register every page as an entity and rewrite pages_json
    /// with the reference sequence. Idempotent — versions whose
    /// pages all carry ids are skipped, and a version whose
    /// fragment cannot be read or split is left untouched (its
    /// reads keep working through the legacy fragment fallback).
    /// Page bindings gain their page-id addressing the same way:
    /// (version, slot) resolves to the version's page reference.
    pub(crate) fn migrate_page_entities(&self) -> SResult<()> {
        // Incremental posture (audit N6): the scan below only
        // selects versions that still carry id-less pages, and
        // versions whose migration already failed once are
        // remembered by id (settings) and not retried on every
        // launch — a single corrupt version must not tax every
        // startup with a full fragment parse forever. Failed
        // versions keep reading through the fragment fallback.
        let mut failed: Vec<String> = self
            .get_setting("page_entity_migration_failed")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let failed_before = failed.clone();
        let pending: Vec<(String, String, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id, fragment_hash, pages_json FROM versions WHERE pages_json LIKE '%\"id\":\"\"%'")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        for (version_id, fragment_hash, pages_json) in &pending {
            if failed.contains(version_id) {
                continue;
            }
            let mut pages: Vec<PageInfo> =
                serde_json::from_str(pages_json).unwrap_or_default();
            if pages.iter().all(|p| !p.id.is_empty()) {
                continue;
            }
            let Ok(bytes) = self.file_get(fragment_hash) else {
                failed.push(version_id.clone());
                continue;
            };
            let Ok(pkg) = Package::load(&bytes) else {
                failed.push(version_id.clone());
                continue;
            };
            let Ok(singles) = crate::pptx::split(&pkg) else {
                failed.push(version_id.clone());
                continue;
            };
            if singles.len() != pages.len() {
                failed.push(version_id.clone());
                continue;
            }
            let mut filled = true;
            for (i, page) in pages.iter_mut().enumerate() {
                if !page.id.is_empty() {
                    continue;
                }
                let Ok(single_bytes) = singles[i].to_bytes() else {
                    filled = false;
                    break;
                };
                match self.register_page(&page.fp, &page.title, &page.desc, &single_bytes) {
                    Ok(rec) => page.id = rec.id,
                    Err(_) => {
                        filled = false;
                        break;
                    }
                }
            }
            if !filled {
                failed.push(version_id.clone());
                continue;
            }
            if self
                .conn
                .execute(
                    "UPDATE versions SET pages_json=?2 WHERE id=?1",
                    params![
                        version_id,
                        serde_json::to_string(&pages).unwrap_or_default()
                    ],
                )
                .is_err()
            {
                failed.push(version_id.clone());
                continue;
            }
        }
        if failed != failed_before {
            let _ = self.set_setting(
                "page_entity_migration_failed",
                &serde_json::to_string(&failed).unwrap_or_default(),
            );
        }
        // Page bindings: align page-id addressing with the
        // (version, slot) resolution. This began as a fill
        // of the empty values the entity-ization ALTER left
        // behind; verlabel round 3 widens it to stale values
        // too — a stored id can name a page that has since
        // left the version at that slot (draft page removal
        // shifts the slot onto a surviving page while the
        // row keeps the removed page's id), and the label
        // reads key on the stored id, so a stale end never
        // hits again. An end is rewritten only when its
        // resolution is deterministic (the version loads,
        // the slot is in bounds, the page there carries an
        // id) and disagrees with the stored value; an end
        // that does not resolve — version gone, slot out of
        // bounds, an un-entitized version in the failed set
        // above — keeps its stored value untouched, never
        // blanked, never guessed. Once every resolvable end
        // agrees with its resolution the pass writes
        // nothing, so repeated opens are no-ops.
        let bindings: Vec<(String, String, i64, String, String, i64, String)> = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, from_version_id, from_slot, from_page_id, to_version_id, to_slot, to_page_id FROM page_bindings",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, String>(6)?,
                    ))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        for (binding_id, from_vid, from_slot, from_stored, to_vid, to_slot, to_stored) in &bindings {
            let page_id_at = |vid: &str, slot: i64| -> Option<String> {
                if slot < 0 {
                    return None;
                }
                self.get_version(vid)
                    .ok()
                    .and_then(|v| v.pages.get(slot as usize).map(|p| p.id.clone()))
                    .filter(|id| !id.is_empty())
            };
            let from_pid =
                page_id_at(from_vid, *from_slot).unwrap_or_else(|| from_stored.clone());
            let to_pid = page_id_at(to_vid, *to_slot).unwrap_or_else(|| to_stored.clone());
            if from_pid == *from_stored && to_pid == *to_stored {
                continue;
            }
            // Best-effort like the rest of this migration: one
            // binding's write failure must not fail the open.
            let _ = self.conn.execute(
                "UPDATE page_bindings SET from_page_id=?2, to_page_id=?3 WHERE id=?1",
                params![binding_id, from_pid, to_pid],
            );
        }
        // Page bindings: backfill the language attribution
        // (merge-by-language foundation, user ruling
        // 2026-12-02) for rows written before the column
        // existed — the bound (to-side) page's language at
        // migration time, the same value creation writes
        // today; the from side is the fallback when the
        // target version is gone. Rows whose endpoints are
        // both gone keep the empty attribution (readers
        // derive it live, the pre-attribution behavior).
        // Best-effort, like the page-id fill above.
        let unattributed: Vec<(String, String, String)> = {
            let mut stmt = match self.conn.prepare(
                "SELECT id, from_version_id, to_version_id FROM page_bindings WHERE lang=''",
            ) {
                Ok(s) => s,
                Err(_) => return Ok(()),
            };
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        for (binding_id, from_vid, to_vid) in &unattributed {
            let lang = if self.get_version(to_vid).is_ok() {
                self.binding_lang_of(to_vid)
            } else if self.get_version(from_vid).is_ok() {
                self.binding_lang_of(from_vid)
            } else {
                continue;
            };
            let _ = self.conn.execute(
                "UPDATE page_bindings SET lang=?2 WHERE id=?1",
                params![binding_id, lang],
            );
        }
        Ok(())
    }
}
