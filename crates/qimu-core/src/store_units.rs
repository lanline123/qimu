//! Content-library storage, split out of `store.rs` along its
//! section banners (structure audit 2026-12-01): units and
//! versions, publish governance, version tags, page bindings
//! and search. Every item is an `impl Store` block; the move
//! is byte-equivalent and no call site changes.

use crate::auth::{new_id, now_ms};
use crate::pptx::Package;
use crate::semver::SemVer;
use crate::store::*;
use crate::text::{slide_desc, slide_full_text, slide_title};
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

// ==================== content library ====================

impl Store {
    fn row_to_unit(r: &rusqlite::Row) -> rusqlite::Result<UnitRec> {
        Ok(UnitRec {
            id: r.get(0)?,
            name: r.get(1)?,
            folder_id: r.get(2)?,
            group_id: r.get(3)?,
            maintainer: r.get(4)?,
            lead_lang: r.get(5)?,
            description: r.get(6)?,
            current_revision: r.get(7)?,
            created_ms: r.get(8)?,
            sort: r.get(9)?,
        })
    }

    /// Home-scope gate for new entities (sidebar isolation as a
    /// data constraint, not just client discipline — unified
    /// content model, user ruling 2026-11-25): a content unit may
    /// only be created under a content-scope folder, an index
    /// only under an index-scope folder. No folder at all (None
    /// or empty) is the virtual 未分类 home and always legal. A
    /// folder id that does not exist, or whose scope belongs to
    /// another surface's tree, is refused with a plain error
    /// instead of landing as-is. Every creation path funnels
    /// through here: the REST handlers, the client's local
    /// dispatch, import, and internal derivations all call
    /// create_unit / create_index.
    pub(crate) fn check_home_folder(
        &self,
        folder_id: Option<&str>,
        want_scope: &str,
        what: &str,
    ) -> SResult<()> {
        let Some(fid) = folder_id.filter(|f| !f.is_empty()) else {
            return Ok(());
        };
        let folder = self.list_folders()?.into_iter().find(|f| f.id == fid);
        match folder {
            None => Err("目标文件夹不存在".into()),
            Some(f) if f.scope == want_scope => Ok(()),
            Some(f) => {
                let area = match f.scope.as_str() {
                    "showroom" => "演示·公共",
                    "library" => "演示·我的",
                    "inbox" => "演示·分享",
                    "content" => "页面",
                    "index" => "索引",
                    _ => "其他",
                };
                Err(format!(
                    "{what}不能建在这个文件夹下：该文件夹属于「{area}」目录"
                ))
            }
        }
    }

    pub fn create_unit(
        &self,
        name: &str,
        folder_id: Option<&str>,
        group_id: &str,
        maintainer: &str,
        lead_lang: &str,
        description: &str,
    ) -> SResult<UnitRec> {
        self.check_home_folder(folder_id, "content", "内容块")?;
        let id = new_id("unt");
        // New units land at the end of the wall order (the
        // folders' create does the same with its sort column).
        let sort: i64 = self
            .conn
            .query_row("SELECT COALESCE(MAX(sort),0)+1 FROM units", [], |r| {
                r.get(0)
            })
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT INTO units(id, name, folder_id, group_id, maintainer, lead_lang, description, current_revision, created_ms, sort) VALUES(?1,?2,?3,?4,?5,?6,?7,1,?8,?9)",
                params![id, name, folder_id, group_id, maintainer, lead_lang, description, now_ms(), sort],
            )
            .map_err(db_err)?;
        self.get_unit(&id)
    }

    pub fn get_unit(&self, id: &str) -> SResult<UnitRec> {
        self.conn
            .query_row(
                "SELECT id, name, folder_id, group_id, maintainer, lead_lang, description, current_revision, created_ms, sort FROM units WHERE id=?1",
                params![id],
                Self::row_to_unit,
            )
            .map_err(db_err)
    }

    pub fn list_units(&self, visible: Option<&HashSet<String>>) -> SResult<Vec<UnitRec>> {
        let all = {
            let mut stmt = self
                .conn
                .prepare("SELECT id, name, folder_id, group_id, maintainer, lead_lang, description, current_revision, created_ms, sort FROM units ORDER BY sort, name")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], Self::row_to_unit)
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        let trashed = self.trashed_ids("unit")?;
        let all: Vec<UnitRec> = all
            .into_iter()
            .filter(|u| !trashed.contains(&u.id))
            .collect();
        Ok(match visible {
            None => all,
            Some(set) => all
                .into_iter()
                .filter(|u| set.contains(&u.group_id))
                .collect(),
        })
    }

    pub fn update_unit(
        &self,
        id: &str,
        name: Option<&str>,
        folder_id: Option<Option<&str>>,
        maintainer: Option<&str>,
        description: Option<&str>,
    ) -> SResult<UnitRec> {
        let mut u = self.get_unit(id)?;
        if let Some(n) = name {
            u.name = n.into();
        }
        if let Some(f) = folder_id {
            // Moving a unit is a home change like creating one
            // (audit N3): the create-side scope gate must hold
            // here too, or sidebar isolation is creation-time
            // discipline only and the unit lands in another
            // surface's tree (or a dangling folder) and vanishes
            // from every wall.
            self.check_home_folder(f, "content", "内容块")?;
            u.folder_id = f.map(|s| s.to_string());
        }
        if let Some(m) = maintainer {
            u.maintainer = m.into();
        }
        if let Some(d) = description {
            u.description = d.into();
        }
        self.conn
            .execute(
                "UPDATE units SET name=?2, folder_id=?3, maintainer=?4, description=?5 WHERE id=?1",
                params![u.id, u.name, u.folder_id, u.maintainer, u.description],
            )
            .map_err(db_err)?;
        self.get_unit(id)
    }

    pub fn bump_unit_revision(&self, unit_id: &str) -> SResult<i64> {
        self.conn
            .execute(
                "UPDATE units SET current_revision = current_revision + 1 WHERE id=?1",
                params![unit_id],
            )
            .map_err(db_err)?;
        Ok(self.get_unit(unit_id)?.current_revision)
    }

    /// Move one or more units (content-wall card drag-and-drop,
    /// user ruling 2026-11-25): rehome the batch into
    /// `target_folder` (None = the folder-less tail group) and
    /// seat it in front of `before_id` there (None = last). The
    /// batch keeps its current relative order. Persistence is
    /// the folders' caliber, not a new one: the single global
    /// `sort` column is renumbered over the whole library along
    /// folder groups, which is exactly the order `list_units`
    /// returns and the wall renders group by group, so every
    /// folder's relative card order is preserved. The home gate
    /// is `update_unit`'s (`check_home_folder`): the target must
    /// be a content-scope folder, so a drag can never file a
    /// block into another surface's tree. A `before_id` that is
    /// inside the batch or absent from the target group seats
    /// the batch at the group's end.
    pub fn move_units(
        &self,
        ids: &[String],
        target_folder: Option<&str>,
        before_id: Option<&str>,
    ) -> SResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.check_home_folder(target_folder, "content", "内容块")?;
        let all = self.list_units(None)?;
        let folders = self.list_folders()?;
        // Group key of a unit: its folder's id when that folder
        // still exists, "" for the folder-less tail group (the
        // wall renders dangling-folder units in the tail group
        // too, so the two share one order).
        let key_of = |u: &UnitRec| -> String {
            match &u.folder_id {
                Some(fid) if folders.iter().any(|f| &f.id == fid) => fid.clone(),
                _ => String::new(),
            }
        };
        // The batch in current list (display) order.
        let want: HashSet<&String> = ids.iter().collect();
        let mut batch: Vec<String> = Vec::new();
        for u in &all {
            if want.contains(&u.id) && !batch.contains(&u.id) {
                batch.push(u.id.clone());
            }
        }
        if batch.len() != want.len() {
            return Err("要移动的内容块不存在".into());
        }
        let target_key = match target_folder {
            Some(fid) if !fid.is_empty() => fid.to_string(),
            _ => String::new(),
        };
        // Per-folder groups, each in current list order.
        let mut groups: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for u in &all {
            groups.entry(key_of(u)).or_default().push(u.id.clone());
        }
        for list in groups.values_mut() {
            list.retain(|x| !batch.contains(x));
        }
        let list = groups.entry(target_key.clone()).or_default();
        let pos = before_id
            .and_then(|b| list.iter().position(|x| x == b))
            .unwrap_or(list.len());
        for (off, id) in batch.iter().enumerate() {
            list.insert(pos + off, id.clone());
        }
        // Renumber along the groups: folders in folder-list
        // order, the tail group last. Only intra-group order is
        // visible (the wall groups by folder), and this walk
        // preserves every group's relative order.
        let mut order: Vec<String> = Vec::new();
        for f in &folders {
            if let Some(list) = groups.get(&f.id) {
                order.extend(list.iter().cloned());
            }
        }
        if let Some(list) = groups.get("") {
            order.extend(list.iter().cloned());
        }
        for (key, list) in &groups {
            if !key.is_empty() && !folders.iter().any(|f| &f.id == key) {
                order.extend(list.iter().cloned());
            }
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let new_home: Option<&str> = if target_key.is_empty() {
            None
        } else {
            Some(target_key.as_str())
        };
        for id in &batch {
            tx.execute(
                "UPDATE units SET folder_id=?2 WHERE id=?1",
                params![id, new_home],
            )
            .map_err(db_err)?;
        }
        for (idx, uid) in order.iter().enumerate() {
            tx.execute(
                "UPDATE units SET sort=?2 WHERE id=?1",
                params![uid, (idx + 1) as i64],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn get_or_create_rendition(
        &self,
        unit_id: &str,
        form: &str,
        lang: &str,
    ) -> SResult<RenditionRec> {
        let existing = self
            .conn
            .query_row(
                "SELECT id, unit_id, form, lang FROM renditions WHERE unit_id=?1 AND form=?2 AND lang=?3",
                params![unit_id, form, lang],
                |r| {
                    Ok(RenditionRec {
                        id: r.get(0)?,
                        unit_id: r.get(1)?,
                        form: r.get(2)?,
                        lang: r.get(3)?,
                    })
                },
            )
            .ok();
        if let Some(r) = existing {
            return Ok(r);
        }
        let id = new_id("rnd");
        self.conn
            .execute(
                "INSERT INTO renditions(id, unit_id, form, lang) VALUES(?1,?2,?3,?4)",
                params![id, unit_id, form, lang],
            )
            .map_err(db_err)?;
        Ok(RenditionRec {
            id,
            unit_id: unit_id.into(),
            form: form.into(),
            lang: lang.into(),
        })
    }

    pub fn get_rendition(&self, id: &str) -> SResult<RenditionRec> {
        self.conn
            .query_row(
                "SELECT id, unit_id, form, lang FROM renditions WHERE id=?1",
                params![id],
                |r| {
                    Ok(RenditionRec {
                        id: r.get(0)?,
                        unit_id: r.get(1)?,
                        form: r.get(2)?,
                        lang: r.get(3)?,
                    })
                },
            )
            .map_err(db_err)
    }

    /// The birth language of a brand-new version in this
    /// rendition (per-version language model, user ruling
    /// 2026-12-03): the rendition's own lang, which survives
    /// in the new model as exactly this — the container's
    /// birth language a version with no source version is
    /// stamped with. A missing rendition stamps empty; the
    /// `Store::open` backfill and the read-side fallback
    /// heal an empty stamp, never a wrong one.
    fn rendition_birth_lang(&self, rendition_id: &str) -> String {
        self.get_rendition(rendition_id)
            .map(|r| r.lang)
            .unwrap_or_default()
    }

    pub fn list_renditions(&self, unit_id: &str) -> SResult<Vec<RenditionRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, unit_id, form, lang FROM renditions WHERE unit_id=?1 ORDER BY form, lang")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![unit_id], |r| {
                Ok(RenditionRec {
                    id: r.get(0)?,
                    unit_id: r.get(1)?,
                    form: r.get(2)?,
                    lang: r.get(3)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    fn row_to_version(r: &rusqlite::Row) -> rusqlite::Result<VersionRec> {
        let pages_json: String = r.get(9)?;
        let scripts_json: String = r.get(11)?;
        Ok(VersionRec {
            id: r.get(0)?,
            rendition_id: r.get(1)?,
            semver: r.get(2)?,
            basis_revision: r.get(3)?,
            author: r.get(4)?,
            note: r.get(5)?,
            created_ms: r.get(6)?,
            fragment_hash: r.get(7)?,
            page_count: r.get(8)?,
            pages: serde_json::from_str(&pages_json).unwrap_or_default(),
            status: r.get(10)?,
            scripts: serde_json::from_str(&scripts_json).unwrap_or_default(),
            line_pos: r.get(12)?,
            pub_reason: r.get(13)?,
            pub_by: r.get(14)?,
            pub_at: r.get(15)?,
            lang: r.get(16)?,
        })
    }

    const VERSION_COLS: &'static str = "id, rendition_id, semver, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, scripts_json, line_pos, pub_reason, pub_by, pub_at, lang";

    /// Insert a version from a fragment PPTX: computes per-page fingerprints,
    /// titles and searchable text from the fragment itself.
    pub fn insert_version(
        &self,
        rendition_id: &str,
        semver: SemVer,
        basis_revision: i64,
        author: &str,
        note: &str,
        fragment: &[u8],
        status: &str,
    ) -> SResult<VersionRec> {
        self.insert_version_with_scripts(
            rendition_id,
            semver,
            basis_revision,
            author,
            note,
            fragment,
            status,
            None,
        )
    }

    pub fn insert_version_with_scripts(
        &self,
        rendition_id: &str,
        semver: SemVer,
        basis_revision: i64,
        author: &str,
        note: &str,
        fragment: &[u8],
        status: &str,
        scripts_override: Option<&[String]>,
    ) -> SResult<VersionRec> {
        self.insert_version_maybe_numbered(
            rendition_id,
            Some(semver),
            basis_revision,
            author,
            note,
            fragment,
            status,
            scripts_override,
        )
    }

    /// Insert an UNNUMBERED draft version from a fragment PPTX
    /// (drafts carry no number, user ruling 2026-12-03): the row
    /// is born with the empty-number encoding (semver '', parts
    /// -1) the working draft already uses, status "draft"; the
    /// number is assigned only when the draft is published
    /// (`publish_draft`). No uniqueness check applies — there
    /// is no number to collide, and any number of drafts may
    /// coexist on one line.
    pub fn insert_unnumbered_draft(
        &self,
        rendition_id: &str,
        basis_revision: i64,
        author: &str,
        note: &str,
        fragment: &[u8],
    ) -> SResult<VersionRec> {
        self.insert_version_maybe_numbered(
            rendition_id,
            None,
            basis_revision,
            author,
            note,
            fragment,
            "draft",
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_version_maybe_numbered(
        &self,
        rendition_id: &str,
        semver: Option<SemVer>,
        basis_revision: i64,
        author: &str,
        note: &str,
        fragment: &[u8],
        status: &str,
        scripts_override: Option<&[String]>,
    ) -> SResult<VersionRec> {
        if let Some(sv) = semver {
            self.check_semver_free(rendition_id, sv, None)?;
        }
        let pkg = Package::load(fragment)?;
        let slide_refs = crate::pptx::slides(&pkg)?;
        let mut pages = Vec::new();
        let mut texts = Vec::new();
        let mut scripts = Vec::new();
        for s in &slide_refs {
            let xml = pkg.get_text(&s.part)?;
            pages.push(PageInfo {
                id: String::new(),
                fp: s.fingerprint.clone(),
                title: slide_title(&xml),
                desc: slide_desc(&xml),
            });
            texts.push(slide_full_text(&xml));
            scripts.push(crate::text::notes_text(&pkg, &s.part));
        }
        if let Some(override_notes) = scripts_override {
            if override_notes.len() != pages.len() {
                return Err("讲稿数量与页面数量不匹配".into());
            }
            scripts = override_notes.to_vec();
        }
        // Page entity-ization: split the fragment and register
        // every page as an independent entity; the version stores
        // the ordered page-reference sequence (pages_json carries
        // each page's entity id). Unchanged pages re-register to
        // their existing entities, so editing one page of a version
        // mints exactly one new page entity and leaves every other
        // reference untouched. If the split disagrees with the
        // slide listing (exotic package), the version degrades to
        // id-less pages, which read through the fragment fallback.
        // Registration failures are no longer swallowed whole
        // (audit N8): a version whose pages all failed to
        // register would carry an id-less reference sequence,
        // and id-addressed excerpts over it (notably a landed
        // version's) silently resolve to nothing. A published
        // (normal) version in that state is refused outright;
        // partial failure keeps the version — reads fall back
        // to the fragment — but is reported on stderr.
        let mut entity_failures = 0usize;
        match crate::pptx::split(&pkg) {
            Ok(singles) if singles.len() == pages.len() => {
                for (i, page) in pages.iter_mut().enumerate() {
                    match singles[i]
                        .to_bytes()
                        .and_then(|b| self.register_page(&page.fp, &page.title, &page.desc, &b))
                    {
                        Ok(rec) => page.id = rec.id,
                        Err(_) => entity_failures += 1,
                    }
                }
            }
            _ => entity_failures = pages.len(),
        }
        if entity_failures > 0 {
            eprintln!(
                "insert_version: {entity_failures}/{} pages failed entity registration (rendition {rendition_id})",
                pages.len()
            );
            if entity_failures == pages.len() && status == "normal" {
                return Err("页面实体登记全部失败，已发布的版本未写入".into());
            }
        }
        let hash = self.file_put(fragment)?;
        let id = new_id("ver");
        let line_pos = self.birth_line_pos(rendition_id)?;
        // A version born already published (import, landing,
        // direct insert) is stamped with its birth instant —
        // the same instant as its created_ms; any other birth
        // state leaves the stamp at 0 (never published).
        let at = now_ms();
        // Birth language stamp (per-version language model,
        // user ruling 2026-12-03): a brand-new version takes
        // its rendition's birth language.
        let birth_lang = self.rendition_birth_lang(rendition_id);
        self.conn
            .execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, line_pos, published_ms, lang) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
                params![
                    id,
                    rendition_id,
                    semver.map(|s| s.to_string()).unwrap_or_default(),
                    semver.map(|s| semver_part(s.major)).unwrap_or(-1),
                    semver.map(|s| semver_part(s.minor)).unwrap_or(-1),
                    semver.map(|s| semver_part(s.patch)).unwrap_or(-1),
                    basis_revision,
                    author,
                    note,
                    at,
                    hash,
                    pages.len() as i64,
                    serde_json::to_string(&pages).unwrap_or_default(),
                    texts.join("\n"),
                    status,
                    serde_json::to_string(&scripts).unwrap_or_default(),
                    line_pos,
                    if status == "normal" { at } else { 0 },
                    birth_lang
                ],
            )
            .map_err(db_err)?;
        self.get_version(&id)
    }

    /// Insert a version directly from a page-reference sequence:
    /// `pages` already carry their page entity ids, and the caller
    /// supplies the per-page searchable texts and speaker scripts
    /// aligned with them. Unlike `insert_version_with_scripts`
    /// this performs NO package work at all — no load, no split,
    /// no fingerprinting — because the staged import (line ⑤) has
    /// already registered every page as an entity in its single
    /// pass over the source; the version's structure IS this
    /// reference sequence. `fragment` is the version's
    /// materialized fragment bytes (for a one-page version, the
    /// page's own single-page package; for a grouped version, the
    /// one assembly of the member singles) — the byte-exact chains
    /// downstream (submission staging verifies SHA-256 against
    /// `fragment_hash`) require it to exist, so a caller must
    /// supply it: `None` is refused at birth (audit N8, below).
    /// The one legitimate byte-less birth — a lazy-import wrapper
    /// whose page has not been split yet — goes through
    /// `insert_pending_version_from_pages`, never through here.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_version_from_pages(
        &self,
        rendition_id: &str,
        semver: SemVer,
        basis_revision: i64,
        author: &str,
        note: &str,
        status: &str,
        pages: &[PageInfo],
        texts: &[String],
        scripts: &[String],
        fragment: Option<&[u8]>,
    ) -> SResult<VersionRec> {
        // N8 (chain line): a None fragment used to land as
        // fragment_hash = "" and only failed much later, far
        // from the cause — at submission-package build, where
        // the byte chain reads the hash back and finds nothing.
        // Fail here, at the version's birth, with the cause
        // named: every caller of THIS entry has the bytes, and a
        // caller with nothing byte-facing must not create
        // byte-chained versions.
        let hash = match fragment {
            Some(bytes) => self.file_put(bytes)?,
            None => {
                return Err(
                    "建版本缺少片段字节：无字节的版本会让投稿组包在远处失败，请传入片段"
                        .into(),
                )
            }
        };
        self.insert_version_from_pages_hashed(
            rendition_id,
            Some(semver),
            basis_revision,
            author,
            note,
            status,
            pages,
            texts,
            scripts,
            hash,
        )
    }

    /// Insert an UNNUMBERED draft version from a page-reference
    /// sequence (drafts carry no number, user ruling
    /// 2026-12-03): same byte contract as
    /// `insert_version_from_pages` — the caller supplies the
    /// materialized fragment — but the row is born with the
    /// empty-number encoding (semver '', parts -1) and status
    /// "draft"; the number is assigned only at `publish_draft`.
    /// This is the birth every draft-producing path uses
    /// (block merges, cross-language page moves, …).
    #[allow(clippy::too_many_arguments)]
    pub fn insert_draft_from_pages(
        &self,
        rendition_id: &str,
        basis_revision: i64,
        author: &str,
        note: &str,
        pages: &[PageInfo],
        texts: &[String],
        scripts: &[String],
        fragment: &[u8],
    ) -> SResult<VersionRec> {
        let hash = self.file_put(fragment)?;
        self.insert_version_from_pages_hashed(
            rendition_id,
            None,
            basis_revision,
            author,
            note,
            "draft",
            pages,
            texts,
            scripts,
            hash,
        )
    }

    /// Insert a NOT-YET-MATERIALIZED version from a page-reference
    /// sequence: the lazy import's wrapper birth. The page has
    /// not been split at open time — splitting it eagerly would
    /// defeat the lazy open — so the version is born with an
    /// empty `fragment_hash` and is owed exactly one future
    /// write: when the page's split lands, `lazy_split_page`
    /// registers the page entity and points this version at the
    /// entity's stored package via `set_version_fragment_hash`,
    /// after which the wrapper is indistinguishable from a
    /// staged import's stage-1 version.
    ///
    /// This does NOT reopen the hole audit N8 closed. The N8
    /// guard on `insert_version_from_pages` stands untouched for
    /// every byte-facing caller; this entry is reachable only
    /// from `lazy_open`, and the version it creates lives inside
    /// a durable `pending_imports` record that tracks the debt
    /// until the split pays it. The byte chains are guarded at
    /// their own doors in the meantime: `version_fragment_bytes`
    /// and `version_page_packages_legacy` refuse an empty-hash
    /// version with the cause named, at the point of use, instead
    /// of failing far away on a missing content-addressed file.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_pending_version_from_pages(
        &self,
        rendition_id: &str,
        semver: SemVer,
        basis_revision: i64,
        author: &str,
        note: &str,
        status: &str,
        pages: &[PageInfo],
        texts: &[String],
        scripts: &[String],
    ) -> SResult<VersionRec> {
        self.insert_version_from_pages_hashed(
            rendition_id,
            Some(semver),
            basis_revision,
            author,
            note,
            status,
            pages,
            texts,
            scripts,
            String::new(),
        )
    }

    /// The shared insert body behind `insert_version_from_pages`,
    /// `insert_pending_version_from_pages` and
    /// `insert_draft_from_pages`: the reference sequence checks
    /// and the row write, with the fragment hash already decided
    /// by the entry point. A `None` number writes the
    /// empty-number encoding and skips the uniqueness check —
    /// only unnumbered-draft births pass `None`.
    #[allow(clippy::too_many_arguments)]
    fn insert_version_from_pages_hashed(
        &self,
        rendition_id: &str,
        semver: Option<SemVer>,
        basis_revision: i64,
        author: &str,
        note: &str,
        status: &str,
        pages: &[PageInfo],
        texts: &[String],
        scripts: &[String],
        hash: String,
    ) -> SResult<VersionRec> {
        if scripts.len() != pages.len() {
            return Err("讲稿数量与页面数量不匹配".into());
        }
        if texts.len() != pages.len() {
            return Err("页面文本数量与页面数量不匹配".into());
        }
        // This API's whole contract is the reference sequence:
        // a page without an entity id is not a reference
        // (audit N8) — refuse instead of storing a sequence
        // excerpt resolution will silently read as empty.
        if pages.iter().any(|p| p.id.is_empty()) {
            return Err("页引用缺少实体 id，版本未写入".into());
        }
        if let Some(sv) = semver {
            self.check_semver_free(rendition_id, sv, None)?;
        }
        let id = new_id("ver");
        let line_pos = self.birth_line_pos(rendition_id)?;
        // Born-published stamp, same rule as
        // insert_version_with_scripts: 'normal' at birth is
        // stamped with the birth instant, anything else 0.
        let at = now_ms();
        // Birth language stamp (per-version language model,
        // user ruling 2026-12-03): a brand-new version takes
        // its rendition's birth language.
        let birth_lang = self.rendition_birth_lang(rendition_id);
        self.conn
            .execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, line_pos, published_ms, lang) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
                params![
                    id,
                    rendition_id,
                    semver.map(|s| s.to_string()).unwrap_or_default(),
                    semver.map(|s| semver_part(s.major)).unwrap_or(-1),
                    semver.map(|s| semver_part(s.minor)).unwrap_or(-1),
                    semver.map(|s| semver_part(s.patch)).unwrap_or(-1),
                    basis_revision,
                    author,
                    note,
                    at,
                    hash,
                    pages.len() as i64,
                    serde_json::to_string(&pages).unwrap_or_default(),
                    texts.join("\n"),
                    status,
                    serde_json::to_string(&scripts).unwrap_or_default(),
                    line_pos,
                    if status == "normal" { at } else { 0 },
                    birth_lang
                ],
            )
            .map_err(db_err)?;
        self.get_version(&id)
    }

    /// Replace a version's per-page scripts. Editing scripts never bumps
    /// the version or the content revision (§3.16).
    pub fn set_version_scripts(&self, version_id: &str, scripts: &[String]) -> SResult<()> {
        let n = self
            .conn
            .execute(
                "UPDATE versions SET scripts_json=?2 WHERE id=?1",
                params![
                    version_id,
                    serde_json::to_string(scripts).unwrap_or_default()
                ],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("版本不存在".into());
        }
        Ok(())
    }

    /// Rewrite a DRAFT version's page order in place (the #101
    /// draft wall's drag reorder, user ruling 2026-11-25). The
    /// draft is the working copy, so — like `set_version_scripts`
    /// — the edit lands on the version row itself and never bumps
    /// a version; published (normal / recalled) versions are
    /// immutable history and are refused at this door.
    /// `page_ids` must be exactly the draft's current page
    /// references in the new order (same multiset; duplicates
    /// matched by occurrence). Pages and their aligned scripts
    /// move together, and the stored fragment is rebuilt from
    /// the page packages in the new order through the birth
    /// path's own `pptx::reassemble`, so fragment-order
    /// consumers (fragment download, the page editor's base
    /// package, legacy id-less thumbs) can never diverge from
    /// the reference sequence. Bindings keep addressing the same
    /// pages: their page-id columns already name them, and their
    /// slot columns are rewritten through the same permutation
    /// (a missing mark's to_slot = -1 addresses no page and
    /// stays). An identity order is a no-op success — no write.
    pub fn reorder_draft_pages(
        &self,
        version_id: &str,
        page_ids: &[String],
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        // Numbered drafts and the unnumbered working draft are
        // both editable working copies; published / recalled /
        // rejected versions are closed history.
        if ver.status != "draft" && ver.status != "working" {
            return Err("只有草稿版本可以调整页序".into());
        }
        let cur: Vec<String> = ver.pages.iter().map(|p| p.id.clone()).collect();
        if cur.iter().any(|id| id.is_empty()) {
            return Err("该草稿的页面尚未实体化，无法调整页序".into());
        }
        if page_ids.len() != cur.len() {
            return Err("页序与草稿页面不一致，请刷新后重试".into());
        }
        // perm[new_pos] = old_pos, occurrence-stable so a page
        // referenced twice keeps its two slots distinguishable.
        let mut used = vec![false; cur.len()];
        let mut perm: Vec<usize> = Vec::with_capacity(cur.len());
        for id in page_ids {
            match cur.iter().enumerate().find(|(i, c)| !used[*i] && *c == id) {
                Some((i, _)) => {
                    used[i] = true;
                    perm.push(i);
                }
                None => return Err("页序与草稿页面不一致，请刷新后重试".into()),
            }
        }
        if perm.iter().enumerate().all(|(new, old)| new == *old) {
            return Ok(ver);
        }
        // Rebuild the fragment in the new order BEFORE touching
        // the row: any failure here leaves the draft untouched.
        let singles = self.version_page_packages(&ver)?;
        if singles.len() != cur.len() {
            return Err("草稿页面组包数量不一致，无法调整页序".into());
        }
        let ordered: Vec<Package> = perm.iter().map(|&old| singles[old].clone()).collect();
        let frag = crate::pptx::reassemble(&ordered)?;
        let hash = self.file_put(&frag.to_bytes()?)?;
        let pages: Vec<PageInfo> = perm.iter().map(|&old| ver.pages[old].clone()).collect();
        let scripts: Vec<String> = perm
            .iter()
            .map(|&old| ver.scripts.get(old).cloned().unwrap_or_default())
            .collect();
        // text_all is the pages' search concatenation: rebuild
        // it in the new order when every page's text re-reads
        // cleanly; a page that cannot be re-read keeps the
        // stored concatenation (search matching is
        // order-insensitive) rather than failing the reorder.
        let text_all = ordered
            .iter()
            .map(|pkg| -> Option<String> {
                let slide = crate::pptx::slides(pkg).ok()?.into_iter().next()?;
                let xml = pkg.get_text(&slide.part).ok()?;
                Some(crate::text::slide_full_text(&xml))
            })
            .collect::<Option<Vec<_>>>()
            .map(|texts| texts.join("\n"));
        let pages_json = serde_json::to_string(&pages).unwrap_or_default();
        let scripts_json = serde_json::to_string(&scripts).unwrap_or_default();
        match text_all {
            Some(text_all) => {
                self.conn
                    .execute(
                        "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, text_all=?5 WHERE id=?1",
                        params![version_id, pages_json, scripts_json, hash, text_all],
                    )
                    .map_err(db_err)?;
            }
            None => {
                self.conn
                    .execute(
                        "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4 WHERE id=?1",
                        params![version_id, pages_json, scripts_json, hash],
                    )
                    .map_err(db_err)?;
            }
        }
        // Binding slots that address this draft's pages follow
        // the same permutation; their page-id columns already
        // name the pages and do not change. Stale slots outside
        // the draft's range are left as they lie.
        let rend = self.get_rendition(&ver.rendition_id)?;
        let mut new_pos_of = vec![0usize; perm.len()];
        for (new, old) in perm.iter().enumerate() {
            new_pos_of[*old] = new;
        }
        for b in self.list_page_bindings(&rend.unit_id)? {
            let remap = |slot: i64, hit: bool| -> i64 {
                if hit && slot >= 0 && (slot as usize) < new_pos_of.len() {
                    new_pos_of[slot as usize] as i64
                } else {
                    slot
                }
            };
            let from_slot = remap(b.from_slot, b.from_version_id == version_id);
            let to_slot = remap(b.to_slot, b.to_version_id == version_id);
            if from_slot != b.from_slot || to_slot != b.to_slot {
                self.conn
                    .execute(
                        "UPDATE page_bindings SET from_slot=?2, to_slot=?3 WHERE id=?1",
                        params![b.id, from_slot, to_slot],
                    )
                    .map_err(db_err)?;
            }
        }
        self.get_version(version_id)
    }

    /// Remove pages from a DRAFT / WORKING version in place
    /// (the #31 working-page cut): the surviving pages keep
    /// their order, the fragment is rebuilt from their
    /// packages BEFORE the row is touched (the reorder path's
    /// discipline), and binding slots that address this
    /// version's pages follow the survivors — a slot whose
    /// page was removed lands on the survivor that followed
    /// it (its page-id column still names the removed page).
    /// Published history is closed to this entry — a draft is
    /// the only editable face — and a version never empties:
    /// the last page stays.
    pub fn remove_draft_pages(
        &self,
        version_id: &str,
        page_ids: &[String],
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        if ver.status != "draft" && ver.status != "working" {
            return Err("只有草稿版本可以移除页面".into());
        }
        let cur: Vec<String> = ver.pages.iter().map(|p| p.id.clone()).collect();
        if cur.iter().any(|id| id.is_empty()) {
            return Err("该草稿的页面尚未实体化，无法移除页面".into());
        }
        // Occurrence-stable resolution of the removal set,
        // the reorder path's discipline: an id the draft does
        // not hold refuses the whole removal, untouched.
        let mut used = vec![false; cur.len()];
        let mut removed: Vec<usize> = Vec::with_capacity(page_ids.len());
        for id in page_ids {
            match cur.iter().enumerate().find(|(i, c)| !used[*i] && *c == id) {
                Some((i, _)) => {
                    used[i] = true;
                    removed.push(i);
                }
                None => return Err("页序与草稿页面不一致，请刷新后重试".into()),
            }
        }
        if removed.is_empty() {
            return Ok(ver);
        }
        if removed.len() >= cur.len() {
            return Err("不能移除全部页面（至少保留一页）".into());
        }
        removed.sort_unstable();
        let keep: Vec<usize> = (0..cur.len()).filter(|i| !removed.contains(i)).collect();
        // Rebuild the fragment in the surviving order BEFORE
        // touching the row: any failure here leaves the draft
        // exactly as it was.
        let singles = self.version_page_packages(&ver)?;
        if singles.len() != cur.len() {
            return Err("草稿页面组包数量不一致，无法移除页面".into());
        }
        let ordered: Vec<Package> = keep.iter().map(|&old| singles[old].clone()).collect();
        let frag = crate::pptx::reassemble(&ordered)?;
        let hash = self.file_put(&frag.to_bytes()?)?;
        let pages: Vec<PageInfo> = keep.iter().map(|&old| ver.pages[old].clone()).collect();
        let scripts: Vec<String> = keep
            .iter()
            .map(|&old| ver.scripts.get(old).cloned().unwrap_or_default())
            .collect();
        // text_all rebuilt like the reorder path: only when
        // every surviving page re-reads cleanly.
        let text_all = ordered
            .iter()
            .map(|pkg| -> Option<String> {
                let slide = crate::pptx::slides(pkg).ok()?.into_iter().next()?;
                let xml = pkg.get_text(&slide.part).ok()?;
                Some(crate::text::slide_full_text(&xml))
            })
            .collect::<Option<Vec<_>>>()
            .map(|texts| texts.join("\n"));
        let pages_json = serde_json::to_string(&pages).unwrap_or_default();
        let scripts_json = serde_json::to_string(&scripts).unwrap_or_default();
        match text_all {
            Some(text_all) => {
                self.conn
                    .execute(
                        "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, text_all=?5, page_count=?6 WHERE id=?1",
                        params![version_id, pages_json, scripts_json, hash, text_all, pages.len() as i64],
                    )
                    .map_err(db_err)?;
            }
            None => {
                self.conn
                    .execute(
                        "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, page_count=?5 WHERE id=?1",
                        params![version_id, pages_json, scripts_json, hash, pages.len() as i64],
                    )
                    .map_err(db_err)?;
            }
        }
        // Binding slots that address this version's pages
        // follow the survivors (the reorder path's remap
        // discipline); a removed page's slot lands on the
        // survivor that followed it — the last survivor when
        // the removed page was last.
        let rend = self.get_rendition(&ver.rendition_id)?;
        let new_pos_of = |old: usize| -> i64 {
            if removed.contains(&old) {
                let before = keep.iter().filter(|&&k| k < old).count();
                before.min(keep.len() - 1) as i64
            } else {
                keep.iter().position(|&k| k == old).unwrap_or(0) as i64
            }
        };
        for b in self.list_page_bindings(&rend.unit_id)? {
            let remap = |slot: i64, hit: bool| -> i64 {
                if hit && slot >= 0 && (slot as usize) < cur.len() {
                    new_pos_of(slot as usize)
                } else {
                    slot
                }
            };
            let from_slot = remap(b.from_slot, b.from_version_id == version_id);
            let to_slot = remap(b.to_slot, b.to_version_id == version_id);
            if from_slot != b.from_slot || to_slot != b.to_slot {
                self.conn
                    .execute(
                        "UPDATE page_bindings SET from_slot=?2, to_slot=?3 WHERE id=?1",
                        params![b.id, from_slot, to_slot],
                    )
                    .map_err(db_err)?;
            }
        }
        self.get_version(version_id)
    }

    /// Atomically move pages between two versions of this
    /// library (deferred cut, stage 1): the pages named by
    /// entity id leave the source version's reference sequence
    /// and land in the target version's sequence at `dst_pos`
    /// (None = append), in the order `page_ids` names them —
    /// the caller passes them in source order. Both endpoints
    /// must be editable surfaces (draft / working): published
    /// history is never rewritten (user ruling 2026-11-25 —
    /// the governed reorder / insert entries seed a working
    /// draft instead of touching a published row), and the two
    /// renditions must speak the same language, language lines
    /// being separate homes by design. Moving within one
    /// version is the same math over one row; `dst_pos` then
    /// addresses the sequence after the moved pages lift out.
    ///
    /// Everything is built BEFORE the write transaction opens
    /// (both fragments reassembled from per-page packages,
    /// both search texts re-read, the binding remap planned),
    /// so a build failure changes nothing. The writes then run
    /// in ONE transaction whose every statement's affected-row
    /// count is checked; any failure rolls the whole move
    /// back, source and target byte-identical.
    ///
    /// Bindings follow page ENTITIES (their page-id columns,
    /// the addressing of record, never change): a binding side
    /// that addresses a moved page has its (version, slot)
    /// mirror re-pointed at the page's new home; sides
    /// addressing unmoved pages have their slots recomputed
    /// against the new sequences — occurrence-stable, the
    /// reorder path's permutation discipline. Affected rows
    /// are found by version reference, not by owning unit, so
    /// cross-unit rows whose target side names either version
    /// are maintained too (a superset of the per-unit scans
    /// the draft paths perform). Negative slots (missing
    /// marks) address no page and are left alone, as are stale
    /// slots outside a sequence's range.
    pub fn move_version_pages(
        &self,
        src_version_id: &str,
        dst_version_id: &str,
        page_ids: &[String],
        dst_pos: Option<usize>,
    ) -> SResult<MoveReport> {
        let src = self.get_version(src_version_id)?;
        let dst = self.get_version(dst_version_id)?;
        let same_version = src_version_id == dst_version_id;
        if src.status != "draft" && src.status != "working" {
            return Err("只有草稿版本可以移出页面（已发布版本不可改写）".into());
        }
        if dst.status != "draft" && dst.status != "working" {
            return Err("只有草稿版本可以移入页面（已发布版本不可改写）".into());
        }
        let src_rend = self.get_rendition(&src.rendition_id)?;
        let dst_rend = self.get_rendition(&dst.rendition_id)?;
        if src_rend.lang != dst_rend.lang {
            return Err(format!(
                "源版本与目标版本语言不一致（{} → {}），不能迁移页面",
                crate::store::badge_lang_name(&src_rend.lang),
                crate::store::badge_lang_name(&dst_rend.lang)
            ));
        }
        if page_ids.is_empty() {
            return Err("未选择页面".into());
        }
        // Entity addressing is the move's coordinate system:
        // a version still carrying id-less pages cannot take
        // part (the draft paths' standing refusal).
        if src.pages.iter().any(|p| p.id.is_empty()) || dst.pages.iter().any(|p| p.id.is_empty()) {
            return Err("版本页面尚未实体化，无法迁移页面".into());
        }
        // Occurrence-stable resolution of the moved set (the
        // remove path's discipline), kept in caller order:
        // `page_ids` IS the landing order of the moved block.
        let cur: Vec<String> = src.pages.iter().map(|p| p.id.clone()).collect();
        let mut used = vec![false; cur.len()];
        let mut picked: Vec<usize> = Vec::with_capacity(page_ids.len());
        for id in page_ids {
            match cur.iter().enumerate().find(|(i, c)| !used[*i] && *c == id) {
                Some((i, _)) => {
                    used[i] = true;
                    picked.push(i);
                }
                None => return Err("待迁移页面不全在源版本中，请刷新后重试".into()),
            }
        }
        if !same_version && picked.len() >= cur.len() {
            return Err("不能移出全部页面（源版本至少保留一页）".into());
        }
        // Landing position: cross-version it addresses the
        // target's current sequence; same-version it addresses
        // the sequence after the moved pages lift out.
        let dst_len = if same_version {
            cur.len() - picked.len()
        } else {
            dst.pages.len()
        };
        let pos = dst_pos.unwrap_or(dst_len);
        if pos > dst_len {
            return Err("插入位置越界".into());
        }
        // ---- build phase: no row is touched in this phase ----
        let src_singles = self.version_page_packages(&src)?;
        if src_singles.len() != cur.len() {
            return Err("源版本页面组包数量不一致，无法迁移".into());
        }
        let keep: Vec<usize> = (0..cur.len()).filter(|i| !used[*i]).collect();
        let pick = |pages: &[PageInfo]| -> Vec<PageInfo> {
            picked.iter().map(|&o| pages[o].clone()).collect()
        };
        let survivors = |pages: &[PageInfo]| -> Vec<PageInfo> {
            keep.iter().map(|&o| pages[o].clone()).collect()
        };
        let pick_s = |scripts: &[String]| -> Vec<String> {
            picked
                .iter()
                .map(|&o| scripts.get(o).cloned().unwrap_or_default())
                .collect()
        };
        let survivors_s = |scripts: &[String]| -> Vec<String> {
            keep.iter()
                .map(|&o| scripts.get(o).cloned().unwrap_or_default())
                .collect()
        };
        let moved_pages = pick(&src.pages);
        let moved_scripts = pick_s(&src.scripts);
        let moved_pkgs: Vec<Package> = picked.iter().map(|&o| src_singles[o].clone()).collect();
        let src_pages = survivors(&src.pages);
        let src_scripts = survivors_s(&src.scripts);
        let src_pkgs: Vec<Package> = keep.iter().map(|&o| src_singles[o].clone()).collect();
        // The target's new sequence: its own pages with the
        // moved block spliced in at `pos` (same-version: the
        // survivors with the block spliced back in).
        let (dst_pages, dst_scripts, dst_pkgs) = if same_version {
            let mut pages: Vec<PageInfo> = Vec::with_capacity(cur.len());
            pages.extend(src_pages[..pos].iter().cloned());
            pages.extend(moved_pages.iter().cloned());
            pages.extend(src_pages[pos..].iter().cloned());
            let mut scripts: Vec<String> = Vec::with_capacity(cur.len());
            scripts.extend(src_scripts[..pos].iter().cloned());
            scripts.extend(moved_scripts.iter().cloned());
            scripts.extend(src_scripts[pos..].iter().cloned());
            let mut pkgs: Vec<Package> = Vec::with_capacity(cur.len());
            pkgs.extend(src_pkgs[..pos].iter().cloned());
            pkgs.extend(moved_pkgs.iter().cloned());
            pkgs.extend(src_pkgs[pos..].iter().cloned());
            (pages, scripts, pkgs)
        } else {
            let dst_singles = self.version_page_packages(&dst)?;
            if dst_singles.len() != dst.pages.len() {
                return Err("目标版本页面组包数量不一致，无法迁移".into());
            }
            let mut pages: Vec<PageInfo> = Vec::with_capacity(dst.pages.len() + picked.len());
            pages.extend(dst.pages[..pos].iter().cloned());
            pages.extend(moved_pages.iter().cloned());
            pages.extend(dst.pages[pos..].iter().cloned());
            let mut scripts: Vec<String> = Vec::with_capacity(dst.pages.len() + picked.len());
            scripts.extend(dst.scripts[..pos.min(dst.scripts.len())].iter().cloned());
            scripts.extend(moved_scripts.iter().cloned());
            scripts.extend(dst.scripts[pos.min(dst.scripts.len())..].iter().cloned());
            let mut pkgs: Vec<Package> = Vec::with_capacity(dst_singles.len() + picked.len());
            pkgs.extend(dst_singles[..pos].iter().cloned());
            pkgs.extend(moved_pkgs.iter().cloned());
            pkgs.extend(dst_singles[pos..].iter().cloned());
            (pages, scripts, pkgs)
        };
        // Rebuild a version's fragment + search text from its
        // new package sequence (the reorder path's text
        // discipline: the text is rebuilt only when every page
        // re-reads cleanly, else the stored concatenation
        // stays). file_put is content-addressed file storage,
        // outside the database transaction by design.
        let rebuild = |pkgs: &[Package]| -> SResult<(String, Option<String>)> {
            let frag = crate::pptx::reassemble(pkgs)?;
            let hash = self.file_put(&frag.to_bytes()?)?;
            let text_all = pkgs
                .iter()
                .map(|pkg| -> Option<String> {
                    let slide = crate::pptx::slides(pkg).ok()?.into_iter().next()?;
                    let xml = pkg.get_text(&slide.part).ok()?;
                    Some(crate::text::slide_full_text(&xml))
                })
                .collect::<Option<Vec<_>>>()
                .map(|texts| texts.join("\n"));
            Ok((hash, text_all))
        };
        let (dst_hash, dst_text) = rebuild(&dst_pkgs)?;
        let (src_hash, src_text) = if same_version {
            (String::new(), None)
        } else {
            rebuild(&src_pkgs)?
        };
        // ---- binding remap plan ----
        // Per old slot of the source: its (version, new slot)
        // home after the move. Survivors stay; moved pages
        // re-home to the target at their landing slots.
        let mut src_slot_map: Vec<(String, i64)> = vec![(String::new(), -1); cur.len()];
        for (r, &o) in keep.iter().enumerate() {
            let ni = if same_version && r >= pos {
                r + picked.len()
            } else {
                r
            };
            src_slot_map[o] = (src_version_id.to_string(), ni as i64);
        }
        for (k, &o) in picked.iter().enumerate() {
            src_slot_map[o] = (dst_version_id.to_string(), (pos + k) as i64);
        }
        let dst_slot_map: Vec<i64> = (0..dst.pages.len())
            .map(|j| (j + if j >= pos { picked.len() } else { 0 }) as i64)
            .collect();
        let affected: Vec<PageBindingRec> = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort FROM page_bindings WHERE from_version_id=?1 OR from_version_id=?2 OR to_version_id=?1 OR to_version_id=?2",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![src_version_id, dst_version_id], |r| {
                    Ok(PageBindingRec {
                        id: r.get(0)?,
                        unit_id: r.get(1)?,
                        from_version_id: r.get(2)?,
                        from_slot: r.get(3)?,
                        to_version_id: r.get(4)?,
                        to_slot: r.get(5)?,
                        kind: r.get(6)?,
                        author: r.get(7)?,
                        created_ms: r.get(8)?,
                        from_page_id: r.get(9)?,
                        to_page_id: r.get(10)?,
                        lang: r.get(11)?,
                        sort: r.get(12)?,
                    })
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        struct BindingMove {
            id: String,
            from_version_id: String,
            from_slot: i64,
            to_version_id: String,
            to_slot: i64,
        }
        let mut binding_moves: Vec<BindingMove> = Vec::new();
        for b in &affected {
            let remap_side = |ver: &str, slot: i64| -> (String, i64) {
                if slot < 0 {
                    return (ver.to_string(), slot);
                }
                if ver == src_version_id {
                    match src_slot_map.get(slot as usize) {
                        Some(m) => m.clone(),
                        None => (ver.to_string(), slot),
                    }
                } else if ver == dst_version_id && !same_version {
                    match dst_slot_map.get(slot as usize) {
                        Some(&n) => (ver.to_string(), n),
                        None => (ver.to_string(), slot),
                    }
                } else {
                    (ver.to_string(), slot)
                }
            };
            let (fv, fs) = remap_side(&b.from_version_id, b.from_slot);
            let (tv, ts) = remap_side(&b.to_version_id, b.to_slot);
            if fv != b.from_version_id
                || fs != b.from_slot
                || tv != b.to_version_id
                || ts != b.to_slot
            {
                binding_moves.push(BindingMove {
                    id: b.id.clone(),
                    from_version_id: fv,
                    from_slot: fs,
                    to_version_id: tv,
                    to_slot: ts,
                });
            }
        }
        // ---- write phase: ONE transaction, row counts checked ----
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        {
            let write_version = |version_id: &str,
                                 pages: &[PageInfo],
                                 scripts: &[String],
                                 hash: &str,
                                 text_all: &Option<String>|
             -> SResult<()> {
                let pages_json = serde_json::to_string(pages).unwrap_or_default();
                let scripts_json = serde_json::to_string(scripts).unwrap_or_default();
                let n = match text_all {
                    Some(text) => tx
                        .execute(
                            "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, text_all=?5, page_count=?6 WHERE id=?1",
                            params![version_id, pages_json, scripts_json, hash, text, pages.len() as i64],
                        )
                        .map_err(db_err)?,
                    None => tx
                        .execute(
                            "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, page_count=?5 WHERE id=?1",
                            params![version_id, pages_json, scripts_json, hash, pages.len() as i64],
                        )
                        .map_err(db_err)?,
                };
                if n != 1 {
                    return Err("版本写入未生效，迁移已回滚".into());
                }
                Ok(())
            };
            if same_version {
                write_version(
                    src_version_id,
                    &dst_pages,
                    &dst_scripts,
                    &dst_hash,
                    &dst_text,
                )?;
            } else {
                write_version(
                    src_version_id,
                    &src_pages,
                    &src_scripts,
                    &src_hash,
                    &src_text,
                )?;
                write_version(
                    dst_version_id,
                    &dst_pages,
                    &dst_scripts,
                    &dst_hash,
                    &dst_text,
                )?;
            }
        }
        for u in &binding_moves {
            let n = tx
                .execute(
                    "UPDATE page_bindings SET from_version_id=?2, from_slot=?3, to_version_id=?4, to_slot=?5 WHERE id=?1",
                    params![
                        u.id,
                        u.from_version_id,
                        u.from_slot,
                        u.to_version_id,
                        u.to_slot
                    ],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err("绑定写入未生效，迁移已回滚".into());
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(MoveReport {
            moved: picked.len(),
            src_version: src_version_id.to_string(),
            dst_version: dst_version_id.to_string(),
        })
    }

    /// Batched split move (deferred cut, the wall landing's
    /// per-page form): move ONE page each out of a source
    /// version into several EMPTY draft / working versions —
    /// the freshly-ensured receiving drafts of blocks the
    /// gesture just created — in ONE transaction. This is
    /// `move_version_pages` specialized to the shape that
    /// landing produces (every destination empty, every leg
    /// a single page landing at slot 0), so the source is
    /// disassembled and rewritten exactly once however many
    /// legs the gesture carries; the per-leg loop it
    /// replaces re-split and re-wrote the source for every
    /// page. Each destination's fragment is its page's own
    /// single package reassembled alone — the exact package
    /// list a per-leg move into an empty version builds —
    /// and the binding remap is the sequential composition
    /// of the per-leg remaps stated in one pass: a
    /// survivor's final slot is its rank among survivors, a
    /// moved page's home is (its leg's version, 0), and a
    /// destination's own pre-existing slots cannot exist
    /// (it was empty), so no destination-side map is
    /// needed. All-or-nothing: any validation or write
    /// failure rolls the whole batch back, source and
    /// destinations byte-identical. The report's
    /// `dst_version` is empty — the move has many
    /// destinations; `moved` counts the pages.
    pub fn move_version_pages_split(
        &self,
        src_version_id: &str,
        legs: &[(String, String)],
    ) -> SResult<MoveReport> {
        if legs.is_empty() {
            return Err("未选择页面".into());
        }
        let src = self.get_version(src_version_id)?;
        if src.status != "draft" && src.status != "working" {
            return Err("只有草稿版本可以移出页面（已发布版本不可改写）".into());
        }
        if src.pages.iter().any(|p| p.id.is_empty()) {
            return Err("版本页面尚未实体化，无法迁移页面".into());
        }
        let src_rend = self.get_rendition(&src.rendition_id)?;
        // Every destination must exist, be an editable
        // surface of the source's language line, be EMPTY
        // (a fresh receiving draft), and be distinct from
        // the source and from one another.
        let mut dsts: Vec<VersionRec> = Vec::with_capacity(legs.len());
        for (dst_id, _) in legs {
            if dst_id == src_version_id {
                return Err("目标版本不能是源版本".into());
            }
            if dsts.iter().any(|d| &d.id == dst_id) {
                return Err("目标版本重复".into());
            }
            let dst = self.get_version(dst_id)?;
            if dst.status != "draft" && dst.status != "working" {
                return Err("只有草稿版本可以移入页面（已发布版本不可改写）".into());
            }
            if !dst.pages.is_empty() {
                return Err("目标版本不是空版本，不能批量移入".into());
            }
            let dst_rend = self.get_rendition(&dst.rendition_id)?;
            if src_rend.lang != dst_rend.lang {
                return Err(format!(
                    "源版本与目标版本语言不一致（{} → {}），不能迁移页面",
                    crate::store::badge_lang_name(&src_rend.lang),
                    crate::store::badge_lang_name(&dst_rend.lang)
                ));
            }
            dsts.push(dst);
        }
        // Occurrence-stable resolution of the moved set
        // against the source, in caller order (the move
        // primitive's discipline): each leg names one page.
        let cur: Vec<String> = src.pages.iter().map(|p| p.id.clone()).collect();
        let mut used = vec![false; cur.len()];
        let mut picked: Vec<usize> = Vec::with_capacity(legs.len());
        for (_, page_id) in legs {
            match cur.iter().enumerate().find(|(i, c)| !used[*i] && *c == page_id) {
                Some((i, _)) => {
                    used[i] = true;
                    picked.push(i);
                }
                None => return Err("待迁移页面不全在源版本中，请刷新后重试".into()),
            }
        }
        if picked.len() >= cur.len() {
            return Err("不能移出全部页面（源版本至少保留一页）".into());
        }
        let keep: Vec<usize> = (0..cur.len()).filter(|i| !used[*i]).collect();
        // ---- build phase: the source is split ONCE ----
        let src_singles = self.version_page_packages(&src)?;
        if src_singles.len() != cur.len() {
            return Err("源版本页面组包数量不一致，无法迁移".into());
        }
        // The move primitive's rebuild discipline, verbatim:
        // fragment reassembled from the package sequence,
        // search text rebuilt only when every page re-reads
        // cleanly.
        let rebuild = |pkgs: &[Package]| -> SResult<(String, Option<String>)> {
            let frag = crate::pptx::reassemble(pkgs)?;
            let hash = self.file_put(&frag.to_bytes()?)?;
            let text_all = pkgs
                .iter()
                .map(|pkg| -> Option<String> {
                    let slide = crate::pptx::slides(pkg).ok()?.into_iter().next()?;
                    let xml = pkg.get_text(&slide.part).ok()?;
                    Some(crate::text::slide_full_text(&xml))
                })
                .collect::<Option<Vec<_>>>()
                .map(|texts| texts.join("\n"));
            Ok((hash, text_all))
        };
        let src_pkgs: Vec<Package> = keep.iter().map(|&o| src_singles[o].clone()).collect();
        let (src_hash, src_text) = rebuild(&src_pkgs)?;
        let src_pages: Vec<PageInfo> = keep.iter().map(|&o| src.pages[o].clone()).collect();
        let src_scripts: Vec<String> = keep
            .iter()
            .map(|&o| src.scripts.get(o).cloned().unwrap_or_default())
            .collect();
        let mut dst_built: Vec<(String, Option<String>)> = Vec::with_capacity(legs.len());
        for &o in &picked {
            dst_built.push(rebuild(&src_singles[o..o + 1])?);
        }
        // ---- binding remap plan (composed) ----
        // Per old slot of the source: its (version, new
        // slot) home after the whole batch. Only bindings
        // addressing the source can be affected — the
        // destinations did not exist when any binding was
        // written, and an empty destination's slot map is
        // the identity, exactly as in the per-leg remap.
        let mut src_slot_map: Vec<(String, i64)> = vec![(String::new(), -1); cur.len()];
        for (r, &o) in keep.iter().enumerate() {
            src_slot_map[o] = (src_version_id.to_string(), r as i64);
        }
        for (k, &o) in picked.iter().enumerate() {
            src_slot_map[o] = (legs[k].0.clone(), 0);
        }
        let affected: Vec<PageBindingRec> = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort FROM page_bindings WHERE from_version_id=?1 OR to_version_id=?1",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![src_version_id], |r| {
                    Ok(PageBindingRec {
                        id: r.get(0)?,
                        unit_id: r.get(1)?,
                        from_version_id: r.get(2)?,
                        from_slot: r.get(3)?,
                        to_version_id: r.get(4)?,
                        to_slot: r.get(5)?,
                        kind: r.get(6)?,
                        author: r.get(7)?,
                        created_ms: r.get(8)?,
                        from_page_id: r.get(9)?,
                        to_page_id: r.get(10)?,
                        lang: r.get(11)?,
                        sort: r.get(12)?,
                    })
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        struct BindingMove {
            id: String,
            from_version_id: String,
            from_slot: i64,
            to_version_id: String,
            to_slot: i64,
        }
        let mut binding_moves: Vec<BindingMove> = Vec::new();
        for b in &affected {
            let remap_side = |ver: &str, slot: i64| -> (String, i64) {
                if slot < 0 {
                    return (ver.to_string(), slot);
                }
                if ver == src_version_id {
                    match src_slot_map.get(slot as usize) {
                        Some(m) => m.clone(),
                        None => (ver.to_string(), slot),
                    }
                } else {
                    (ver.to_string(), slot)
                }
            };
            let (fv, fs) = remap_side(&b.from_version_id, b.from_slot);
            let (tv, ts) = remap_side(&b.to_version_id, b.to_slot);
            if fv != b.from_version_id
                || fs != b.from_slot
                || tv != b.to_version_id
                || ts != b.to_slot
            {
                binding_moves.push(BindingMove {
                    id: b.id.clone(),
                    from_version_id: fv,
                    from_slot: fs,
                    to_version_id: tv,
                    to_slot: ts,
                });
            }
        }
        // ---- write phase: ONE transaction, row counts checked ----
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        {
            let write_version = |version_id: &str,
                                 pages: &[PageInfo],
                                 scripts: &[String],
                                 hash: &str,
                                 text_all: &Option<String>|
             -> SResult<()> {
                let pages_json = serde_json::to_string(pages).unwrap_or_default();
                let scripts_json = serde_json::to_string(scripts).unwrap_or_default();
                let n = match text_all {
                    Some(text) => tx
                        .execute(
                            "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, text_all=?5, page_count=?6 WHERE id=?1",
                            params![version_id, pages_json, scripts_json, hash, text, pages.len() as i64],
                        )
                        .map_err(db_err)?,
                    None => tx
                        .execute(
                            "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, page_count=?5 WHERE id=?1",
                            params![version_id, pages_json, scripts_json, hash, pages.len() as i64],
                        )
                        .map_err(db_err)?,
                };
                if n != 1 {
                    return Err("版本写入未生效，迁移已回滚".into());
                }
                Ok(())
            };
            write_version(src_version_id, &src_pages, &src_scripts, &src_hash, &src_text)?;
            for (k, dst) in dsts.iter().enumerate() {
                let o = picked[k];
                let pages = vec![src.pages[o].clone()];
                let scripts = vec![src
                    .scripts
                    .get(o)
                    .cloned()
                    .unwrap_or_default()];
                let (hash, text) = &dst_built[k];
                write_version(&dst.id, &pages, &scripts, hash, text)?;
            }
        }
        for u in &binding_moves {
            let n = tx
                .execute(
                    "UPDATE page_bindings SET from_version_id=?2, from_slot=?3, to_version_id=?4, to_slot=?5 WHERE id=?1",
                    params![
                        u.id,
                        u.from_version_id,
                        u.from_slot,
                        u.to_version_id,
                        u.to_slot
                    ],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err("绑定写入未生效，迁移已回滚".into());
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(MoveReport {
            moved: picked.len(),
            src_version: src_version_id.to_string(),
            dst_version: String::new(),
        })
    }

    /// Replace a draft / working version's WHOLE content in
    /// place with a new fragment (the normal view's overwrite
    /// save, publish governance): the row keeps its identity,
    /// semver and status; its page sequence, scripts, search
    /// text and fragment are rebuilt from the fragment exactly
    /// as an insert builds them (split + page-entity
    /// registration, unchanged pages re-registering to their
    /// existing entities). Numbered drafts and the unnumbered
    /// working draft are both editable working copies;
    /// published / recalled / rejected versions are closed
    /// history and refuse — the same posture
    /// reorder_draft_pages takes. Everything is built BEFORE
    /// the row is touched, so any failure leaves the draft
    /// exactly as it was.
    pub fn replace_draft_content(
        &self,
        version_id: &str,
        fragment: &[u8],
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        if ver.status != "draft" && ver.status != "working" {
            return Err("只有草稿版本可以覆盖内容".into());
        }
        let pkg = Package::load(fragment)?;
        let slide_refs = crate::pptx::slides(&pkg)?;
        let mut pages = Vec::new();
        let mut texts = Vec::new();
        let mut scripts = Vec::new();
        for s in &slide_refs {
            let xml = pkg.get_text(&s.part)?;
            pages.push(PageInfo {
                id: String::new(),
                fp: s.fingerprint.clone(),
                title: slide_title(&xml),
                desc: slide_desc(&xml),
            });
            texts.push(slide_full_text(&xml));
            scripts.push(crate::text::notes_text(&pkg, &s.part));
        }
        // Page entity-ization, the insert path's discipline:
        // a partial registration failure keeps the draft (its
        // id-less pages read through the fragment fallback) but
        // is reported; total failure on a content overwrite
        // would leave the row pointing at pages nothing can
        // address, so it refuses before the row moves.
        let mut entity_failures = 0usize;
        match crate::pptx::split(&pkg) {
            Ok(singles) if singles.len() == pages.len() => {
                for (i, page) in pages.iter_mut().enumerate() {
                    match singles[i]
                        .to_bytes()
                        .and_then(|b| self.register_page(&page.fp, &page.title, &page.desc, &b))
                    {
                        Ok(rec) => page.id = rec.id,
                        Err(_) => entity_failures += 1,
                    }
                }
            }
            _ => entity_failures = pages.len(),
        }
        if entity_failures > 0 {
            eprintln!(
                "replace_draft_content: {entity_failures}/{} pages failed entity registration (version {version_id})",
                pages.len()
            );
            if entity_failures == pages.len() && !pages.is_empty() {
                return Err("页面实体登记全部失败，草稿内容未改动".into());
            }
        }
        let hash = self.file_put(fragment)?;
        let pages_json = serde_json::to_string(&pages).unwrap_or_default();
        let scripts_json = serde_json::to_string(&scripts).unwrap_or_default();
        let text_all = texts.join("\n");
        self.conn
            .execute(
                "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, text_all=?5, page_count=?6 WHERE id=?1",
                params![
                    version_id,
                    pages_json,
                    scripts_json,
                    hash,
                    text_all,
                    pages.len() as i64
                ],
            )
            .map_err(db_err)?;
        // Binding slots that address this draft's pages follow
        // pages that kept their entity id (occurrence-stable,
        // the reorder remap's matching); a slot whose page
        // vanished keeps its number, as a stale slot does
        // there.
        let rend = self.get_rendition(&ver.rendition_id)?;
        let mut used = vec![false; pages.len()];
        let mut new_pos_of: Vec<Option<usize>> = Vec::with_capacity(ver.pages.len());
        for old in &ver.pages {
            let hit = if old.id.is_empty() {
                None
            } else {
                pages
                    .iter()
                    .enumerate()
                    .find(|(i, p)| !used[*i] && p.id == old.id)
                    .map(|(i, _)| {
                        used[i] = true;
                        i
                    })
            };
            new_pos_of.push(hit);
        }
        for b in self.list_page_bindings(&rend.unit_id)? {
            let remap = |slot: i64, hit: bool| -> i64 {
                if hit && slot >= 0 && (slot as usize) < new_pos_of.len() {
                    match new_pos_of[slot as usize] {
                        Some(n) => n as i64,
                        None => slot,
                    }
                } else {
                    slot
                }
            };
            let from_slot = remap(b.from_slot, b.from_version_id == version_id);
            let to_slot = remap(b.to_slot, b.to_version_id == version_id);
            if from_slot != b.from_slot || to_slot != b.to_slot {
                self.conn
                    .execute(
                        "UPDATE page_bindings SET from_slot=?2, to_slot=?3 WHERE id=?1",
                        params![b.id, from_slot, to_slot],
                    )
                    .map_err(db_err)?;
            }
        }
        self.get_version(version_id)
    }

    pub fn get_version(&self, id: &str) -> SResult<VersionRec> {
        self.conn
            .query_row(
                &format!("SELECT {} FROM versions WHERE id=?1", Self::VERSION_COLS),
                params![id],
                Self::row_to_version,
            )
            .map_err(db_err)
    }

    /// Claim (or refresh) the page edit lock under
    /// `lock_key` for one client instance (page edit lock,
    /// phase 1 — design ~/workspace/qimu-pagelock/DESIGN.md
    /// §5.2/§5.3; the split lease's `claim_pending_import`
    /// discipline, moved to a table of its own because the
    /// lock's metadata outgrows three columns and the
    /// versions row is too hot to grow lease columns). The
    /// claim is ONE conditional upsert: it lands only when
    /// the key is free, when its beat has gone stale
    /// (`beat_ms <= stale_before_ms`), or when the caller
    /// already holds it — in which case the same statement
    /// is the heartbeat, restamping `beat_ms`. `started_ms`
    /// survives a self-refresh (a session's start never
    /// drifts) and resets on a takeover. A single statement
    /// is its own transaction and SQLite serializes writers
    /// (WAL + busy_timeout), so two instances racing one key
    /// cannot both observe it free — exactly one holds it
    /// afterwards. Returns whether the caller holds the
    /// lock afterwards, plus the holder row when it does
    /// not (the contention face's evidence).
    pub fn claim_edit_lock(
        &self,
        lock_key: &str,
        version_id: &str,
        unit_id: &str,
        rendition_id: &str,
        entry_slot: i64,
        entry_page_id: &str,
        pid: i64,
        boot: &str,
        now_ms: i64,
        stale_before_ms: i64,
    ) -> SResult<(bool, Option<EditLockRec>)> {
        self.conn
            .execute(
                "INSERT INTO edit_locks(lock_key, version_id, unit_id, rendition_id, entry_slot, entry_page_id, holder_pid, holder_boot, started_ms, beat_ms) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?9) \
                 ON CONFLICT(lock_key) DO UPDATE SET \
                   version_id=excluded.version_id, unit_id=excluded.unit_id, rendition_id=excluded.rendition_id, \
                   entry_slot=excluded.entry_slot, entry_page_id=excluded.entry_page_id, \
                   holder_pid=excluded.holder_pid, holder_boot=excluded.holder_boot, \
                   started_ms=CASE WHEN edit_locks.holder_pid=?7 AND edit_locks.holder_boot=?8 THEN edit_locks.started_ms ELSE excluded.started_ms END, \
                   beat_ms=excluded.beat_ms \
                 WHERE edit_locks.beat_ms<=?10 OR (edit_locks.holder_pid=?7 AND edit_locks.holder_boot=?8)",
                params![
                    lock_key,
                    version_id,
                    unit_id,
                    rendition_id,
                    entry_slot,
                    entry_page_id,
                    pid,
                    boot,
                    now_ms,
                    stale_before_ms
                ],
            )
            .map_err(db_err)?;
        let holder = self.edit_lock_holder(lock_key)?;
        let claimed = holder
            .as_ref()
            .is_some_and(|h| h.holder_pid == pid && h.holder_boot == boot);
        Ok((claimed, if claimed { None } else { holder }))
    }

    /// Release the caller's own edit lock. The identity
    /// predicate makes the delete structurally unable to
    /// drop another instance's row.
    pub fn release_edit_lock(&self, lock_key: &str, pid: i64, boot: &str) -> SResult<()> {
        self.conn
            .execute(
                "DELETE FROM edit_locks WHERE lock_key=?1 AND holder_pid=?2 AND holder_boot=?3",
                params![lock_key, pid, boot],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// The current holder row of one edit lock key, if any
    /// (the contention face and phase 2's write-gate checks
    /// read through here).
    pub fn edit_lock_holder(&self, lock_key: &str) -> SResult<Option<EditLockRec>> {
        let rec = self
            .conn
            .query_row(
                "SELECT lock_key, version_id, unit_id, rendition_id, entry_slot, entry_page_id, holder_pid, holder_boot, started_ms, beat_ms FROM edit_locks WHERE lock_key=?1",
                params![lock_key],
                |r| {
                    Ok(EditLockRec {
                        lock_key: r.get(0)?,
                        version_id: r.get(1)?,
                        unit_id: r.get(2)?,
                        rendition_id: r.get(3)?,
                        entry_slot: r.get(4)?,
                        entry_page_id: r.get(5)?,
                        holder_pid: r.get(6)?,
                        holder_boot: r.get(7)?,
                        started_ms: r.get(8)?,
                        beat_ms: r.get(9)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)?;
        Ok(rec)
    }

    /// Every edit lock row in the library (page edit lock,
    /// phase 2): the #31 version cards' 「编辑中」 badge reads
    /// the live subset through the dispatcher's list arm,
    /// which applies the same liveness rule the write gates
    /// use — this method returns the raw rows.
    pub fn list_edit_locks(&self) -> SResult<Vec<EditLockRec>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT lock_key, version_id, unit_id, rendition_id, entry_slot, entry_page_id, holder_pid, holder_boot, started_ms, beat_ms FROM edit_locks ORDER BY started_ms",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(EditLockRec {
                    lock_key: r.get(0)?,
                    version_id: r.get(1)?,
                    unit_id: r.get(2)?,
                    rendition_id: r.get(3)?,
                    entry_slot: r.get(4)?,
                    entry_page_id: r.get(5)?,
                    holder_pid: r.get(6)?,
                    holder_boot: r.get(7)?,
                    started_ms: r.get(8)?,
                    beat_ms: r.get(9)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Versions of a rendition, newest (highest semver) first.
    /// One version number per rendition (audit L1): inserting or
    /// renumbering onto an existing (major, minor, patch) is
    /// refused, so "the latest" and every resolution over the
    /// rendition stay deterministic. A best-effort unique index
    /// (Store::open) backs this on databases that can take it.
    pub(crate) fn check_semver_free(
        &self,
        rendition_id: &str,
        semver: SemVer,
        exclude_id: Option<&str>,
    ) -> SResult<()> {
        let clash: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM versions WHERE rendition_id=?1 AND major=?2 AND minor=?3 AND patch=?4 AND id IS NOT ?5)",
                params![
                    rendition_id,
                    semver_part(semver.major),
                    semver_part(semver.minor),
                    semver_part(semver.patch),
                    exclude_id
                ],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if clash {
            return Err(format!(
                "该形态版本已存在版本号 {semver}，不能重复使用"
            ));
        }
        Ok(())
    }

    pub fn list_versions(&self, rendition_id: &str) -> SResult<Vec<VersionRec>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {} FROM versions WHERE rendition_id=?1 ORDER BY major DESC, minor DESC, patch DESC, created_ms DESC, rowid DESC",
                Self::VERSION_COLS
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![rendition_id], Self::row_to_version)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        // Trashed versions hide exactly like trashed units /
        // indexes / showroom items hide from their lists (the
        // trash overlay): every consumer of this list — the
        // detail history, latest_version, published resolution,
        // import lookups — sees the version as deleted until the
        // trash row is restored, and purge makes it permanent.
        // Direct reads (get_version) are unaffected, which is
        // what purge / restore / cover resolution rely on.
        let trashed = self.trashed_ids("version")?;
        Ok(rows
            .into_iter()
            .filter(|v| !trashed.contains(&v.id))
            .collect())
    }

    /// The newest surviving version, drafts included: this is
    /// the working-copy accessor the editing faces use (a draft
    /// IS the latest work). Published resolution — what an
    /// index entry, a showroom item or a guest may see — is
    /// `resolve_entry_version`, whose follow-latest arm only
    /// ever lands on a formally published (normal) version
    /// (audit M2). Callers must not serve content to a
    /// distribution face from this accessor.
    pub fn latest_version(&self, rendition_id: &str) -> SResult<Option<VersionRec>> {
        Ok(self.list_versions(rendition_id)?.into_iter().find(|v| {
            // The unnumbered working draft and a not-passed
            // version are never the working head: the draft is
            // reached through `working_version`, and a rejected
            // version is closed business like a recalled one.
            v.status != "recalled" && v.status != "working" && v.status != "rejected"
        }))
    }

    pub fn set_version_status(&self, id: &str, status: &str) -> SResult<()> {
        // A first transition into 'normal' is a publish: stamp
        // published_ms with it (the as-of snapshot resolution
        // keys on the stamp). First stamp wins — a later
        // recall/restore cycle must not move the moment the
        // version first became published content. Every other
        // transition leaves the stamp untouched.
        let n = self
            .conn
            .execute(
                "UPDATE versions SET status=?2, published_ms=CASE WHEN ?2='normal' AND published_ms=0 THEN ?3 ELSE published_ms END WHERE id=?1",
                params![id, status, now_ms()],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("版本不存在".into());
        }
        Ok(())
    }

    pub fn delete_version(&self, id: &str) -> SResult<()> {
        // Publish-pin guard (pin audit N1): a version a live
        // showroom item pins as its formal version is not
        // deletable — deleting it would silently re-resolve the
        // item onto a substitute. The caller must re-push the
        // item or take it down first. Pins of non-live items do
        // not block: their items are not publishing anything.
        let pinned_live: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id WHERE p.version_id = ?1 AND s.state = 'live'",
                params![id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if pinned_live > 0 {
            return Err(
                "该版本正被演示厅条目钉为正式版，不能删除；请先更新该条目的演示推送或将其下架"
                    .into(),
            );
        }
        // Cascade (audit L8): the version's tags and the page
        // bindings addressed at it die with it, instead of
        // lingering as orphans consumers trip over. (Whether a
        // version pinned by a live showroom item may be deleted
        // at all is the pin line's guard, applied separately.)
        self.conn
            .execute("DELETE FROM version_tags WHERE version_id=?1", params![id])
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM page_bindings WHERE from_version_id=?1 OR to_version_id=?1",
                params![id],
            )
            .map_err(db_err)?;
        // Governance rows addressed at the version die with it
        // too (the renumber ledger is kept — it is an audit
        // trail, not working state).
        self.conn
            .execute(
                "DELETE FROM version_lang_mounts WHERE version_id=?1",
                params![id],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM version_use_sel WHERE version_id=?1",
                params![id],
            )
            .map_err(db_err)?;
        let n = self
            .conn
            .execute("DELETE FROM versions WHERE id=?1", params![id])
            .map_err(db_err)?;
        if n == 0 {
            return Err("版本不存在".into());
        }
        Ok(())
    }

    pub fn renumber_version(&self, id: &str, semver: SemVer) -> SResult<()> {
        let cur = self.get_version(id)?;
        self.check_semver_free(&cur.rendition_id, semver, Some(id))?;
        let n = self
            .conn
            .execute(
                "UPDATE versions SET semver=?2, major=?3, minor=?4, patch=?5 WHERE id=?1",
                params![
                    id,
                    semver.to_string(),
                    semver_part(semver.major),
                    semver_part(semver.minor),
                    semver_part(semver.patch)
                ],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("版本不存在".into());
        }
        Ok(())
    }

    // ---------- publish governance (user ruling 2026-11-25) ----------
    //
    // The governance model the #101 rebuild carries: an
    // UNNUMBERED working draft (status "working", semver '' with
    // major/minor/patch = -1 so the rendition-semver unique index
    // and `check_semver_free` never see it as a number), a
    // not-passed state (status "rejected" + pub_* fields), a
    // renumber ledger (`version_renumbers`), a per-rendition
    // version-use marker (`version_use_sel`), explicit history
    // language mounts (`version_lang_mounts`), and a user-arranged
    // display order for the version line (`versions.line_pos`).
    // Numbered drafts (status "draft") are the stock form and
    // keep their existing publish path untouched.

    /// Line position for a version born into a rendition whose
    /// line the user has arranged by dragging history cards:
    /// the new version takes the head (min - 1). An unarranged
    /// line stays position-less, so the stock semver display
    /// order is untouched until the first arrangement.
    fn birth_line_pos(&self, rendition_id: &str) -> SResult<Option<i64>> {
        let min: Option<i64> = self
            .conn
            .query_row(
                "SELECT MIN(line_pos) FROM versions WHERE rendition_id=?1 AND line_pos IS NOT NULL",
                params![rendition_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(min.map(|m| m - 1))
    }

    /// The rendition's unnumbered working draft, if one exists.
    pub fn working_version(&self, rendition_id: &str) -> SResult<Option<VersionRec>> {
        Ok(self
            .list_versions(rendition_id)?
            .into_iter()
            .find(|v| v.status == "working"))
    }

    /// Birth (or fetch) the rendition's unnumbered working
    /// draft: a copy of the current head version's page
    /// reference sequence and scripts, its fragment reassembled
    /// from the page packages exactly the way a draft reorder
    /// rebuilds it. Governance edits (page drags on a published
    /// version, binds, script edits) land on this row; publish
    /// converts it in place, so everything addressed at the row
    /// survives numbering. Refused while the line's latest row
    /// is not a published version: with no published head the
    /// newest draft is the line's only work surface (it
    /// formalizes through its own publish path). Parked drafts
    /// do NOT block seeding once a published head exists —
    /// drafts are unnumbered parked artifacts (2026-12-03), no
    /// longer head claimants the way a preallocated number
    /// used to make them.
    pub fn seed_working_draft(&self, rendition_id: &str, author: &str) -> SResult<VersionRec> {
        if let Some(w) = self.working_version(rendition_id)? {
            return Ok(w);
        }
        let src = self
            .latest_version(rendition_id)?
            .ok_or_else(|| "该形态尚无版本，无法建立未定号草稿".to_string())?;
        if src.status != "normal" {
            return Err("当前已有草稿版本，先处理草稿后再建立未定号草稿".into());
        }
        let singles = self.version_page_packages(&src)?;
        if singles.len() != src.pages.len() {
            return Err("源版本页面组包数量不一致，无法建立未定号草稿".into());
        }
        let frag = crate::pptx::reassemble(&singles)?;
        let hash = self.file_put(&frag.to_bytes()?)?;
        let text_all: String = self
            .conn
            .query_row(
                "SELECT text_all FROM versions WHERE id=?1",
                params![src.id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        let id = new_id("ver");
        self.conn
            .execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, lang) VALUES(?1,?2,'',-1,-1,-1,?3,?4,'',?5,?6,?7,?8,?9,'working',?10,?11)",
                params![
                    id,
                    rendition_id,
                    src.basis_revision,
                    author,
                    now_ms(),
                    hash,
                    src.pages.len() as i64,
                    serde_json::to_string(&src.pages).unwrap_or_default(),
                    text_all,
                    serde_json::to_string(&src.scripts).unwrap_or_default(),
                    // Birth language stamp: the working draft
                    // follows the language of the version it
                    // was seeded from (user ruling 2026-12-03,
                    // decision point 4).
                    src.lang.clone()
                ],
            )
            .map_err(db_err)?;
        self.get_version(&id)
    }

    /// The number a publish assigns to an unnumbered row
    /// (working draft or draft — drafts carry no number since
    /// the 2026-12-03 ruling, so EVERY formalization numbers
    /// here, through this one rule shared by
    /// `publish_working_draft` and `publish_draft`).
    ///
    /// Bump mode: the base is the line's head normal number,
    /// else the highest numbered non-working row's number,
    /// else 0.0.0; the candidate is the base bumped by the
    /// selected segment (default minor), skipping numbers any
    /// row of the rendition already holds.
    ///
    /// Matched mode (`match_version_id`, binding same-number):
    /// the number is the counterpart's, verbatim — no bump, no
    /// skip-ahead. The only same-rendition holder the gate
    /// admits is the counterpart itself; a counterpart without
    /// a number is refused (the caller formalizes the
    /// counterpart first and retries).
    fn publish_number(
        &self,
        rend_id: &str,
        versions: &[VersionRec],
        bump: Option<&str>,
        match_version_id: Option<&str>,
        self_id: &str,
    ) -> SResult<SemVer> {
        let inc = match bump {
            Some(value) => parse_increment(value)?,
            None => crate::semver::Increment::Minor,
        };
        if let Some(partner_id) = match_version_id {
            let partner = self.get_version(partner_id)?;
            if partner.semver.is_empty() {
                return Err("绑定对偶尚未定号，无法同号定稿".into());
            }
            let cand = SemVer::parse(&partner.semver)?;
            let holders: Vec<String> = self
                .conn
                .prepare(
                    "SELECT id FROM versions WHERE rendition_id=?1 AND major=?2 AND minor=?3 AND patch=?4 AND id<>?5",
                )
                .map_err(db_err)?
                .query_map(
                    params![
                        rend_id,
                        semver_part(cand.major),
                        semver_part(cand.minor),
                        semver_part(cand.patch),
                        self_id,
                    ],
                    |r| r.get::<_, String>(0),
                )
                .map_err(db_err)?
                .collect::<Result<Vec<String>, _>>()
                .map_err(db_err)?;
            if holders.iter().any(|h| h != partner_id) {
                return Err(format!("该形态版本已存在版本号 {cand}，不能重复使用"));
            }
            return Ok(cand);
        }
        let base_sv = versions
            .iter()
            .find(|v| v.status == "normal")
            .map(|v| v.semver.clone())
            .or_else(|| {
                versions
                    .iter()
                    .find(|v| v.status != "working" && !v.semver.is_empty())
                    .map(|v| v.semver.clone())
            })
            .and_then(|s| SemVer::parse(&s).ok())
            .unwrap_or(SemVer::new(0, 0, 0));
        let mut cand = base_sv.bumped(inc);
        // The candidate must be free across ALL rows of the
        // rendition.
        let mut guard = 0;
        while self.check_semver_free(rend_id, cand, Some(self_id)).is_err() {
            cand = cand.bumped(inc);
            guard += 1;
            if guard > 10000 {
                return Err("版本号分配失败".into());
            }
        }
        Ok(cand)
    }

    /// The base row for an endpoint's "next number" preview /
    /// assignment: the highest NUMBERED normal-or-draft row of
    /// the rendition, in list order. Since drafts are
    /// unnumbered (2026-12-03), this is in practice the highest
    /// published row; it exists so number computations never
    /// parse an unnumbered row's empty semver (the old
    /// `latest_version`-based computation broke exactly there
    /// once a line's newest row was an unnumbered draft).
    pub fn next_number_base(
        &self,
        rendition_id: &str,
    ) -> SResult<Option<VersionRec>> {
        Ok(self
            .list_versions(rendition_id)?
            .into_iter()
            .find(|v| {
                (v.status == "normal" || v.status == "draft") && !v.semver.is_empty()
            }))
    }

    /// Publish the unnumbered working draft: the SAME row takes
    /// the selected number and turns normal. An empty note takes
    /// the prototype's default text with the count of pages the
    /// draft added over the published head.
    ///
    /// `match_version_id` (binding same-number, user ruling
    /// 2026-12-03): when the draft is being formalized BECAUSE
    /// a binding gesture involved it and its binding
    /// counterpart already carries a number, the draft takes
    /// the counterpart's number verbatim instead of bumping —
    /// bound counterparts share one number while the binding
    /// stands. This is the ONE sanctioned exception to
    /// per-rendition number uniqueness: the clash gate below
    /// admits a same-rendition holder of the number only when
    /// that holder IS the counterpart, and every other
    /// numbering path (insert, renumber, bump publish) keeps
    /// refusing duplicates through check_semver_free. A
    /// counterpart without a number (still an unnumbered
    /// working draft itself) is refused here — the caller
    /// formalizes the counterpart first and retries.
    pub fn publish_working_draft(
        &self,
        version_id: &str,
        note: &str,
        author: &str,
        bump: Option<&str>,
        match_version_id: Option<&str>,
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        if ver.status != "working" {
            return Err("只有未定号草稿可以这样发布".into());
        }
        let rend_id = ver.rendition_id.clone();
        let versions = self.list_versions(&rend_id)?;
        let head_normal = versions.iter().find(|v| v.status == "normal");
        let added = match head_normal {
            Some(h) => {
                let hs: HashSet<&str> = h.pages.iter().map(|p| p.id.as_str()).collect();
                ver.pages
                    .iter()
                    .filter(|p| !hs.contains(p.id.as_str()))
                    .count()
            }
            None => ver.pages.len(),
        };
        let cand = self.publish_number(
            &rend_id,
            &versions,
            bump,
            match_version_id,
            version_id,
        )?;
        let note_final = if note.trim().is_empty() {
            format!("草稿发布为正式最新版本（新增 {} 页）", added)
        } else {
            note.trim().to_string()
        };
        let line_pos = self.birth_line_pos(&rend_id)?;
        // The publish action re-dates the row (created_ms) and
        // stamps the same instant as its publish moment.
        let at = now_ms();
        self.conn
            .execute(
                "UPDATE versions SET semver=?2, major=?3, minor=?4, patch=?5, status='normal', note=?6, author=?7, created_ms=?8, line_pos=?9, published_ms=?10 WHERE id=?1",
                params![
                    version_id,
                    cand.to_string(),
                    semver_part(cand.major),
                    semver_part(cand.minor),
                    semver_part(cand.patch),
                    note_final,
                    author,
                    at,
                    line_pos,
                    at
                ],
            )
            .map_err(db_err)?;
        self.get_version(version_id)
    }

    /// Publish a draft. Drafts carry no number (user ruling
    /// 2026-12-03), so the row takes its number HERE, at
    /// publish time, by the one rule both draft forms publish
    /// by (`publish_number`): the selected segment bumped over
    /// the line's published head — or, with `match_version_id`,
    /// the binding counterpart's number verbatim (binding
    /// same-number, the formalize-on-involvement path). The
    /// old keep-the-preallocated-number path is gone with the
    /// preallocation itself; a publish-time assignment is not
    /// a renumber, so no ledger row is written (same as
    /// `publish_working_draft`). The `author` is accepted for
    /// signature symmetry with the other publish entries; the
    /// row keeps its birth author.
    pub fn publish_draft(
        &self,
        version_id: &str,
        note: Option<&str>,
        _author: &str,
        bump: Option<&str>,
        match_version_id: Option<&str>,
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        if ver.status != "draft" {
            return Err("只有草稿版本可以发布".into());
        }
        let rend_id = ver.rendition_id.clone();
        let versions = self.list_versions(&rend_id)?;
        let cand = self.publish_number(
            &rend_id,
            &versions,
            bump,
            match_version_id,
            version_id,
        )?;
        let note_final = note
            .map(|n| n.trim().to_string())
            .unwrap_or_else(|| ver.note.clone());
        let line_pos = self.birth_line_pos(&rend_id)?;
        self.conn
            .execute(
                "UPDATE versions SET semver=?2, major=?3, minor=?4, patch=?5, status='normal', note=?6, line_pos=?7, published_ms=?8 WHERE id=?1",
                params![
                    version_id,
                    cand.to_string(),
                    semver_part(cand.major),
                    semver_part(cand.minor),
                    semver_part(cand.patch),
                    note_final,
                    line_pos,
                    now_ms()
                ],
            )
            .map_err(db_err)?;
        self.get_version(version_id)
    }

    /// The numbering anchor for a seam insertion whose named
    /// base carries no number (an unnumbered draft — drafts
    /// carry no number since the 2026-12-03 ruling): the
    /// inserted number is the nearest OLDER numbered row's
    /// minor bump; when no older numbered row exists, the seam
    /// sits above the whole numbered line and the inserted
    /// number is the line's highest number bumped (1.0.0 on a
    /// numberless line). `line` is in display order (newest
    /// first) and `k` is the base's index — rows after `k` are
    /// displayed older. The callers' cascades skip unnumbered
    /// rows, so the shifted chain stays monotonic from this
    /// anchor.
    fn seam_insert_number(&self, line: &[VersionRec], k: usize) -> SResult<SemVer> {
        for v in line[k + 1..].iter() {
            if !v.semver.is_empty() {
                return Ok(SemVer::parse(&v.semver)
                    .map_err(|_| "版本线编号无效".to_string())?
                    .bumped(crate::semver::Increment::Minor));
            }
        }
        let mut best: Option<SemVer> = None;
        for v in line.iter() {
            if let Ok(sv) = SemVer::parse(&v.semver) {
                best = Some(match best {
                    Some(b) if b >= sv => b,
                    _ => sv,
                });
            }
        }
        Ok(match best {
            Some(b) => b.bumped(crate::semver::Increment::Minor),
            None => SemVer::new(1, 0, 0),
        })
    }

    /// 定号插入： convert the unnumbered working draft into a
    /// numbered version slotted right after `base_version_id`
    /// in the line (the prototype's applyHistInsert): the
    /// inserted number is base's minor bump, and every version
    /// displayed NEWER than base is minor-bumped in turn (from
    /// base's neighbour toward the head, each strictly above
    /// the last assigned), every shift leaving a renumber
    /// record. The cascade runs over the DISPLAY order — the
    /// line as the user arranged it — exactly like the
    /// prototype's array. Returns the converted version and
    /// the (from, to) shift list in assignment order.
    pub fn insert_working_at(
        &self,
        version_id: &str,
        base_version_id: &str,
        author: &str,
    ) -> SResult<(VersionRec, Vec<(String, String)>)> {
        let ver = self.get_version(version_id)?;
        if ver.status != "working" {
            return Err("只有未定号草稿可以定号插入".into());
        }
        let base = self.get_version(base_version_id)?;
        if base.rendition_id != ver.rendition_id || base.status == "working" {
            return Err("插入基点无效".into());
        }
        let rend_id = ver.rendition_id.clone();
        let line = self.version_line_order(&rend_id)?;
        let Some(k) = line.iter().position(|v| v.id == base.id) else {
            return Err("插入基点不在版本线内".into());
        };
        let inserted = if base.semver.is_empty() {
            // An unnumbered draft as the drop base (drafts
            // carry no number since 2026-12-03): the inserted
            // number anchors on the nearest older numbered row
            // instead of failing (see seam_insert_number).
            self.seam_insert_number(&line, k)?
        } else {
            SemVer::parse(&base.semver)
                .map_err(|_| "基点版本编号无效".to_string())?
                .bumped(crate::semver::Increment::Minor)
        };
        let mut last = inserted;
        let mut plan: Vec<(String, SemVer, SemVer)> = Vec::new();
        for v in line[..k].iter().rev() {
            // Unnumbered rows (drafts) hold no number and
            // never shift.
            if v.semver.is_empty() {
                continue;
            }
            let from = SemVer::parse(&v.semver)
                .map_err(|_| "版本线编号无效".to_string())?;
            let mut nv = from.bumped(crate::semver::Increment::Minor);
            while nv <= last {
                nv = nv.bumped(crate::semver::Increment::Minor);
            }
            plan.push((v.id.clone(), from, nv));
            last = nv;
        }
        let at = now_ms();
        // Phase 1: park every shifting version on a temporary
        // high number so the unique index never sees two rows
        // holding the same number mid-cascade.
        for (idx, (vid, from, _)) in plan.iter().enumerate() {
            let tmp_major = from.major + 1_000_000 + idx as u64;
            self.conn
                .execute(
                    "UPDATE versions SET semver=?2, major=?3 WHERE id=?1",
                    params![vid, format!("{tmp_major}.{}.{}", from.minor, from.patch), tmp_major as i64],
                )
                .map_err(db_err)?;
        }
        // Phase 2: land the final numbers, each with its record.
        let reason = format!("插入新版 {} 于其后，编号级联顺移", inserted);
        for (vid, from, to) in &plan {
            self.conn
                .execute(
                    "UPDATE versions SET semver=?2, major=?3, minor=?4, patch=?5 WHERE id=?1",
                    params![
                        vid,
                        to.to_string(),
                        semver_part(to.major),
                        semver_part(to.minor),
                        semver_part(to.patch)
                    ],
                )
                .map_err(db_err)?;
            self.conn
                .execute(
                    "INSERT INTO version_renumbers(id, version_id, from_semver, to_semver, reason, by, at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![new_id("rnm"), vid, from.to_string(), to.to_string(), reason, author, at],
                )
                .map_err(db_err)?;
        }
        let note = format!(
            "手动拖拽插入归位的新版（以 {} 为基 · 小版本定号）",
            base.semver
        );
        self.conn
            .execute(
                "UPDATE versions SET semver=?2, major=?3, minor=?4, patch=?5, status='normal', note=?6, author=?7, created_ms=?8, published_ms=?9 WHERE id=?1",
                params![
                    version_id,
                    inserted.to_string(),
                    semver_part(inserted.major),
                    semver_part(inserted.minor),
                    semver_part(inserted.patch),
                    note,
                    author,
                    at,
                    at
                ],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT INTO version_renumbers(id, version_id, from_semver, to_semver, reason, by, at_ms) VALUES(?1,?2,'',?3,?4,?5,?6)",
                params![
                    new_id("rnm"),
                    version_id,
                    inserted.to_string(),
                    format!("手动拖拽插入定号（以 {} 为基 · 小版本定号）", base.semver),
                    author,
                    at
                ],
            )
            .map_err(db_err)?;
        // An arranged line keeps its arrangement: the inserted
        // version takes the slot right before its base.
        if line.iter().any(|v| v.line_pos.is_some()) {
            let mut ids: Vec<String> = line.iter().map(|v| v.id.clone()).collect();
            ids.insert(k, version_id.to_string());
            self.set_version_line_order(&rend_id, &ids)?;
        }
        Ok((
            self.get_version(version_id)?,
            plan.iter()
                .map(|(_, f, t)| (f.to_string(), t.to_string()))
                .collect(),
        ))
    }

    /// 缝位新建版本 (user ruling 2026-12-02): birth a version
    /// whose ONLY pages are `fragment`'s, numbered into the
    /// line at the seam the caller names by its base — the
    /// version displayed immediately OLDER than the seam
    /// (`base_version_id`), or None for the seam behind the
    /// oldest version (the line's tail). The numbering is
    /// `insert_working_at`'s, verbatim: the new number is the
    /// base's minor bump and every version displayed newer
    /// than the base is minor-bumped in turn, each shift
    /// leaving a renumber record; at the tail the new version
    /// takes the oldest version's own number and the whole
    /// line shifts up the same way. The version is born
    /// published (status "normal", a numbered card) — NOT
    /// through the working draft: the working draft is the
    /// user's own edit surface and may hold unrelated work,
    /// and it is born as a copy of the head's pages, while
    /// this version must hold the pasted pages and nothing
    /// else. Published history is never rewritten: the seam
    /// creates a row, it never inserts into an existing one.
    /// The new row's basis_revision is the line head's — the
    /// value seed_working_draft would have copied had this
    /// version arrived through the working draft. An arranged
    /// line keeps its arrangement: the new version takes the
    /// display slot at the seam. Returns the new version and
    /// the (from, to) shift list in assignment order.
    pub fn insert_version_at_seam(
        &self,
        rendition_id: &str,
        base_version_id: Option<&str>,
        fragment: &[u8],
        author: &str,
    ) -> SResult<(VersionRec, Vec<(String, String)>)> {
        self.get_rendition(rendition_id)?;
        let line = self.version_line_order(rendition_id)?;
        if line.is_empty() {
            return Err("版本线尚无版本，无法在缝位新建版本".into());
        }
        // The seam's place in the line: the base's index, or
        // the tail (one past the oldest).
        let (k, base_semver, base_note_name) = match base_version_id {
            Some(base_id) => {
                let base = line
                    .iter()
                    .find(|v| v.id == base_id)
                    .ok_or_else(|| "缝位基点不在版本线内".to_string())?;
                if base.status == "working" {
                    return Err("缝位基点无效".into());
                }
                let k = line.iter().position(|v| v.id == base.id).unwrap_or(0);
                let note_name = if base.semver.is_empty() {
                    "未定号草稿".to_string()
                } else {
                    base.semver.clone()
                };
                (k, base.semver.clone(), note_name)
            }
            None => (line.len(), line[line.len() - 1].semver.clone(), String::new()),
        };
        // The numbering plan (insert_working_at's cascade):
        // at a base, the new number is the base's minor bump
        // and the versions displayed newer than the base
        // (line[..k]) shift; at the tail the new version
        // takes the oldest's number and the whole line
        // (line[..len]) shifts up over it. An UNNUMBERED base
        // (a draft — drafts carry no number since 2026-12-03)
        // anchors on the nearest older numbered row instead
        // (see seam_insert_number), and the tail takes the
        // oldest NUMBERED row's number: unnumbered drafts may
        // sit at the tail now and hold no number to take.
        let inserted = if base_version_id.is_some() {
            if base_semver.is_empty() {
                self.seam_insert_number(&line, k)?
            } else {
                SemVer::parse(&base_semver)
                    .map_err(|_| "基点版本编号无效".to_string())?
                    .bumped(crate::semver::Increment::Minor)
            }
        } else {
            let tail = line
                .iter()
                .rev()
                .find(|v| !v.semver.is_empty())
                .ok_or_else(|| "版本线尚无带号版本，无法在缝位新建版本".to_string())?;
            SemVer::parse(&tail.semver)
                .map_err(|_| "基点版本编号无效".to_string())?
        };
        let mut last = inserted;
        let mut plan: Vec<(String, SemVer, SemVer)> = Vec::new();
        for v in line[..k].iter().rev() {
            // Unnumbered rows (drafts) hold no number and
            // never shift.
            if v.semver.is_empty() {
                continue;
            }
            let from = SemVer::parse(&v.semver)
                .map_err(|_| "版本线编号无效".to_string())?;
            let mut nv = from.bumped(crate::semver::Increment::Minor);
            while nv <= last {
                nv = nv.bumped(crate::semver::Increment::Minor);
            }
            plan.push((v.id.clone(), from, nv));
            last = nv;
        }
        let basis_revision = self
            .latest_version(rendition_id)?
            .map(|v| v.basis_revision)
            .unwrap_or(0);
        // Parse and entity-ize the fragment exactly the way
        // insert_version_with_scripts births a version: the
        // new version stores the ordered page-reference
        // sequence, unchanged pages re-registering to their
        // existing entities.
        let pkg = Package::load(fragment)?;
        let slide_refs = crate::pptx::slides(&pkg)?;
        if slide_refs.is_empty() {
            return Err("片段里没有页面，无法新建版本".into());
        }
        let mut pages = Vec::new();
        let mut texts = Vec::new();
        let mut scripts = Vec::new();
        for s in &slide_refs {
            let xml = pkg.get_text(&s.part)?;
            pages.push(PageInfo {
                id: String::new(),
                fp: s.fingerprint.clone(),
                title: slide_title(&xml),
                desc: slide_desc(&xml),
            });
            texts.push(slide_full_text(&xml));
            scripts.push(crate::text::notes_text(&pkg, &s.part));
        }
        let mut entity_failures = 0usize;
        match crate::pptx::split(&pkg) {
            Ok(singles) if singles.len() == pages.len() => {
                for (i, page) in pages.iter_mut().enumerate() {
                    match singles[i]
                        .to_bytes()
                        .and_then(|b| self.register_page(&page.fp, &page.title, &page.desc, &b))
                    {
                        Ok(rec) => page.id = rec.id,
                        Err(_) => entity_failures += 1,
                    }
                }
            }
            _ => entity_failures = pages.len(),
        }
        if entity_failures > 0 {
            eprintln!(
                "insert_version_at_seam: {entity_failures}/{} pages failed entity registration (rendition {rendition_id})",
                pages.len()
            );
            if entity_failures == pages.len() {
                return Err("页面实体登记全部失败，新建版本未写入".into());
            }
        }
        let hash = self.file_put(fragment)?;
        let at = now_ms();
        // Birth language stamp (per-version language model,
        // user ruling 2026-12-03): the seam-born version is
        // brand-new in its rendition and takes its birth
        // language.
        let birth_lang = self.rendition_birth_lang(rendition_id);
        // Phase 1: park every shifting version on a temporary
        // high number so the unique index never sees two rows
        // holding the same number mid-cascade.
        for (idx, (vid, from, _)) in plan.iter().enumerate() {
            let tmp_major = from.major + 1_000_000 + idx as u64;
            self.conn
                .execute(
                    "UPDATE versions SET semver=?2, major=?3 WHERE id=?1",
                    params![vid, format!("{tmp_major}.{}.{}", from.minor, from.patch), tmp_major as i64],
                )
                .map_err(db_err)?;
        }
        // Phase 2: land the final numbers, each with its record.
        let reason = format!("插入新版 {} 于其后，编号级联顺移", inserted);
        for (vid, from, to) in &plan {
            self.conn
                .execute(
                    "UPDATE versions SET semver=?2, major=?3, minor=?4, patch=?5 WHERE id=?1",
                    params![
                        vid,
                        to.to_string(),
                        semver_part(to.major),
                        semver_part(to.minor),
                        semver_part(to.patch)
                    ],
                )
                .map_err(db_err)?;
            self.conn
                .execute(
                    "INSERT INTO version_renumbers(id, version_id, from_semver, to_semver, reason, by, at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![new_id("rnm"), vid, from.to_string(), to.to_string(), reason, author, at],
                )
                .map_err(db_err)?;
        }
        // Phase 3: the new row itself, born published at the
        // seam's number, with its own birth record.
        let note = if base_version_id.is_some() {
            format!("粘贴页新建的版本（以 {} 为基 · 小版本定号）", base_note_name)
        } else {
            "粘贴页新建的版本（版本线末尾 · 小版本定号）".to_string()
        };
        let id = new_id("ver");
        self.conn
            .execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, line_pos, published_ms, lang) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
                params![
                    id,
                    rendition_id,
                    inserted.to_string(),
                    semver_part(inserted.major),
                    semver_part(inserted.minor),
                    semver_part(inserted.patch),
                    basis_revision,
                    author,
                    note,
                    at,
                    hash,
                    pages.len() as i64,
                    serde_json::to_string(&pages).unwrap_or_default(),
                    texts.join("\n"),
                    "normal",
                    serde_json::to_string(&scripts).unwrap_or_default(),
                    Option::<i64>::None,
                    at,
                    birth_lang
                ],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT INTO version_renumbers(id, version_id, from_semver, to_semver, reason, by, at_ms) VALUES(?1,?2,'',?3,?4,?5,?6)",
                params![
                    new_id("rnm"),
                    id,
                    inserted.to_string(),
                    if base_version_id.is_some() {
                        format!("粘贴页在此新建版本定号（以 {} 为基 · 小版本定号）", base_note_name)
                    } else {
                        "粘贴页在此新建版本定号（版本线末尾 · 小版本定号）".to_string()
                    },
                    author,
                    at
                ],
            )
            .map_err(db_err)?;
        // An arranged line keeps its arrangement: the new
        // version takes the display slot at the seam (the
        // base's own slot for a base seam — the base and
        // everything older shift one down; the tail slot for
        // a tail seam).
        if line.iter().any(|v| v.line_pos.is_some()) {
            let mut ids: Vec<String> = line.iter().map(|v| v.id.clone()).collect();
            ids.insert(k, id.clone());
            self.set_version_line_order(rendition_id, &ids)?;
        }
        Ok((
            self.get_version(&id)?,
            plan.iter()
                .map(|(_, f, t)| (f.to_string(), t.to_string()))
                .collect(),
        ))
    }

    /// The rendition's line versions in DISPLAY order: the
    /// user's arranged order when any row carries a line
    /// position, else the stock semver order. Drafts are line
    /// members like any other row — unnumbered since
    /// 2026-12-03, they hold a display slot but no number (in
    /// the stock order they sink below every numbered row).
    /// The working draft is not part of the line (its card
    /// always leads).
    pub fn version_line_order(&self, rendition_id: &str) -> SResult<Vec<VersionRec>> {
        let mut versions: Vec<VersionRec> = self
            .list_versions(rendition_id)?
            .into_iter()
            .filter(|v| v.status != "working")
            .collect();
        if versions.iter().any(|v| v.line_pos.is_some()) {
            versions.sort_by_key(|v| v.line_pos.unwrap_or(i64::MAX));
        }
        Ok(versions)
    }

    /// Write a full display order for the rendition's line
    /// (history-card drag). The id set must be exactly the
    /// line's current numbered versions — a stale order from
    /// an out-of-date page is refused, never half-applied.
    pub fn set_version_line_order(
        &self,
        rendition_id: &str,
        version_ids: &[String],
    ) -> SResult<()> {
        let current = self.version_line_order(rendition_id)?;
        if version_ids.len() != current.len()
            || !current.iter().all(|v| version_ids.contains(&v.id))
        {
            return Err("版本线顺序与当前版本不一致，请刷新后重试".into());
        }
        for (pos, vid) in version_ids.iter().enumerate() {
            self.conn
                .execute(
                    "UPDATE versions SET line_pos=?2 WHERE id=?1 AND rendition_id=?3",
                    params![vid, pos as i64, rendition_id],
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Reorder versions and reassign the existing semver pool
    /// in descending display order. IDs and content stay put;
    /// every changed number is recorded in the renumber ledger.
    /// The pool holds NUMBERED rows only (drafts carry no
    /// number since 2026-12-03): numbers are reassigned among
    /// the numbered rows in display order, while unnumbered
    /// rows keep their display slot (the line_pos write covers
    /// every row) and stay unnumbered.
    pub fn reorder_versions_recorded(
        &self,
        rendition_id: &str,
        version_ids: &[String],
        author: &str,
    ) -> SResult<Vec<(String, String, String)>> {
        let current = self.version_line_order(rendition_id)?;
        if version_ids.len() != current.len()
            || !current.iter().all(|v| version_ids.contains(&v.id))
        {
            return Err("版本线顺序与当前版本不一致，请刷新后重试".into());
        }
        if current
            .iter()
            .zip(version_ids)
            .all(|(version, id)| version.id == *id)
        {
            return Ok(Vec::new());
        }
        let mut pool: Vec<SemVer> = current
            .iter()
            .filter(|v| !v.semver.is_empty())
            .map(|v| SemVer::parse(&v.semver))
            .collect::<Result<_, _>>()?;
        pool.sort_by(|a, b| b.cmp(a));
        let mut pool = pool.into_iter();
        let mut plan = Vec::new();
        for id in version_ids.iter() {
            let row = current
                .iter()
                .find(|v| &v.id == id)
                .ok_or_else(|| "版本线编号无效".to_string())?;
            if row.semver.is_empty() {
                continue;
            }
            let from = SemVer::parse(&row.semver)
                .map_err(|_| "版本线编号无效".to_string())?;
            let to = pool
                .next()
                .ok_or_else(|| "版本线编号无效".to_string())?;
            if from != to {
                plan.push((id.clone(), from, to));
            }
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for (idx, (id, from, _)) in plan.iter().enumerate() {
            let tmp_major = i64::MIN + idx as i64;
            tx.execute(
                "UPDATE versions SET semver=?2, major=?3 WHERE id=?1",
                params![id, format!("{tmp_major}.{}.{}", from.minor, from.patch), tmp_major],
            )
            .map_err(db_err)?;
        }
        let at = now_ms();
        for (id, from, to) in &plan {
            tx.execute(
                "UPDATE versions SET semver=?2, major=?3, minor=?4, patch=?5 WHERE id=?1",
                params![
                    id,
                    to.to_string(),
                    semver_part(to.major),
                    semver_part(to.minor),
                    semver_part(to.patch)
                ],
            )
            .map_err(db_err)?;
            tx.execute(
                "INSERT INTO version_renumbers(id, version_id, from_semver, to_semver, reason, by, at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    new_id("rnm"),
                    id,
                    from.to_string(),
                    to.to_string(),
                    "拖拽版本线后按位置重新编号",
                    author,
                    at
                ],
            )
            .map_err(db_err)?;
        }
        for (pos, id) in version_ids.iter().enumerate() {
            tx.execute(
                "UPDATE versions SET line_pos=?2 WHERE id=?1 AND rendition_id=?3",
                params![id, pos as i64, rendition_id],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(plan
            .into_iter()
            .map(|(id, from, to)| (id, from.to_string(), to.to_string()))
            .collect())
    }

    /// Renumber with a ledger record (the governance 改号）.
    /// `renumber_version` itself is unchanged for its existing
    /// callers; every governance renumber goes through here.
    pub fn renumber_version_recorded(
        &self,
        id: &str,
        semver: SemVer,
        by: &str,
        reason: &str,
    ) -> SResult<()> {
        let cur = self.get_version(id)?;
        let from = cur.semver.clone();
        self.renumber_version(id, semver)?;
        self.conn
            .execute(
                "INSERT INTO version_renumbers(id, version_id, from_semver, to_semver, reason, by, at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![new_id("rnm"), id, from, semver.to_string(), reason, by, now_ms()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// The renumber ledger of one version, oldest first.
    pub fn list_renumbers(&self, version_id: &str) -> SResult<Vec<RenumberRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, version_id, from_semver, to_semver, reason, by, at_ms FROM version_renumbers WHERE version_id=?1 ORDER BY at_ms, rowid")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![version_id], |r| {
                Ok(RenumberRec {
                    id: r.get(0)?,
                    version_id: r.get(1)?,
                    from_semver: r.get(2)?,
                    to_semver: r.get(3)?,
                    reason: r.get(4)?,
                    by: r.get(5)?,
                    at_ms: r.get(6)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Mark a version not-passed （未通过） with its reason.
    /// The state arrives from the review flow outside #101;
    /// the page only renders it. A working draft has no number
    /// to fail and is refused.
    pub fn reject_version(&self, id: &str, reason: &str, by: &str) -> SResult<()> {
        let ver = self.get_version(id)?;
        if ver.status == "working" {
            return Err("未定号草稿不能标记未通过".into());
        }
        let n = self
            .conn
            .execute(
                "UPDATE versions SET status='rejected', pub_reason=?2, pub_by=?3, pub_at=?4 WHERE id=?1",
                params![id, reason, by, now_ms()],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("版本不存在".into());
        }
        Ok(())
    }

    /// Undo a not-passed mark: back to normal, record cleared.
    pub fn restore_version(&self, id: &str) -> SResult<()> {
        let ver = self.get_version(id)?;
        if ver.status != "rejected" {
            return Err("只有未通过版本可以恢复".into());
        }
        // A version published before its rejection keeps its
        // original publish stamp; one that was never published
        // is stamped now — the restore IS its publish.
        self.conn
            .execute(
                "UPDATE versions SET status='normal', pub_reason='', pub_by='', pub_at=0, published_ms=CASE WHEN published_ms=0 THEN ?2 ELSE published_ms END WHERE id=?1",
                params![id, now_ms()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// The version a rendition's line is marked as using
    /// (USE_SEL): a display/governance marker only — entry
    /// resolution never reads it.
    pub fn get_use_sel(&self, unit_id: &str, rendition_id: &str) -> SResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT version_id FROM version_use_sel WHERE unit_id=?1 AND rendition_id=?2",
                params![unit_id, rendition_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)
    }

    /// The in-use version of one rendition (three-key
    /// derivation, user ruling 2026-12-03): among the
    /// rendition's PUBLISHED (normal) versions only —
    /// ① language first: the highest-priority language
    /// present, priority being the configured language
    /// list's order (`configured_lang_codes`) and a version's
    /// language its effective one (`binding_lang_of`: own
    /// stamp, rendition birth language standing in);
    /// ② the use_sel marker, but only when it names a normal
    /// version OF that top language — a marker naming
    /// another language's version does not reach across
    /// languages (ruling 甲: the marker itself is never
    /// rewritten; it takes effect when its language becomes
    /// the rendition's top language);
    /// ③ the highest number (list_versions order is
    /// semver-descending, so the first normal version of the
    /// top language is its head — with no marker, a newer
    /// same-language publication is followed automatically).
    /// A rendition with no published version has no in-use
    /// version. This is the core-side statement of the same
    /// derivation the client applies to detail payloads
    /// (row_using_version / wall_cover_version).
    pub fn line_using_version(
        &self,
        unit_id: &str,
        rendition_id: &str,
    ) -> SResult<Option<VersionRec>> {
        let versions = self.list_versions(rendition_id)?;
        let normals: Vec<&VersionRec> =
            versions.iter().filter(|v| v.status == "normal").collect();
        if normals.is_empty() {
            return Ok(None);
        }
        let order = self.configured_lang_codes();
        let rank = |code: &str| {
            order
                .iter()
                .position(|c| c == code)
                .unwrap_or(usize::MAX)
        };
        // The top language: best rank among the published
        // versions; rank ties (several unlisted languages)
        // keep the earliest in semver-descending list order.
        let mut top: Option<(usize, String)> = None;
        for v in &normals {
            let code = self.binding_lang_of(&v.id);
            let r = rank(&code);
            if top.as_ref().is_none_or(|(tr, _)| r < *tr) {
                top = Some((r, code));
            }
        }
        let (_, top_code) = top.expect("normals is non-empty");
        if let Some(sel) = self.get_use_sel(unit_id, rendition_id)? {
            if let Some(v) = normals.iter().find(|v| v.id == sel) {
                if self.binding_lang_of(&v.id) == top_code {
                    return Ok(Some((*v).clone()));
                }
            }
        }
        Ok(normals
            .iter()
            .find(|v| self.binding_lang_of(&v.id) == top_code)
            .map(|v| (*v).clone()))
    }

    pub fn set_use_sel(
        &self,
        unit_id: &str,
        rendition_id: &str,
        version_id: Option<&str>,
    ) -> SResult<()> {
        match version_id {
            Some(vid) => {
                let ver = self.get_version(vid)?;
                if ver.rendition_id != rendition_id {
                    return Err("选用版本不属于该形态".into());
                }
                self.conn
                    .execute(
                        "INSERT OR REPLACE INTO version_use_sel(unit_id, rendition_id, version_id) VALUES(?1,?2,?3)",
                        params![unit_id, rendition_id, vid],
                    )
                    .map_err(db_err)?;
            }
            None => {
                self.conn
                    .execute(
                        "DELETE FROM version_use_sel WHERE unit_id=?1 AND rendition_id=?2",
                        params![unit_id, rendition_id],
                    )
                    .map_err(db_err)?;
            }
        }
        Ok(())
    }

    /// Explicit history language mounts of a unit (the
    /// prototype's 历史_LANG): which translation hangs on
    /// which version, where a user has cycled the state by
    /// hand. Absence of a row means "derive it" (the client
    /// derives from basis revisions).
    pub fn list_lang_mounts(&self, unit_id: &str) -> SResult<Vec<LangMountRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT unit_id, version_id, lang, state FROM version_lang_mounts WHERE unit_id=?1")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![unit_id], |r| {
                Ok(LangMountRec {
                    unit_id: r.get(0)?,
                    version_id: r.get(1)?,
                    lang: r.get(2)?,
                    state: r.get(3)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn set_lang_mount(
        &self,
        unit_id: &str,
        version_id: &str,
        lang: &str,
        state: &str,
    ) -> SResult<()> {
        if !matches!(state, "synced" | "stale" | "missing") {
            return Err("语言挂载状态无效".into());
        }
        self.get_version(version_id)?;
        self.conn
            .execute(
                "INSERT INTO version_lang_mounts(unit_id, version_id, lang, state, updated_ms) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(unit_id, version_id, lang) DO UPDATE SET state=excluded.state, updated_ms=excluded.updated_ms",
                params![unit_id, version_id, lang, state, now_ms()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    // ---------------- language marking (user ruling 2026-12-01) ----------------

    /// The configured content-language codes: the `languages`
    /// setting stores display names (["中文", "英语", "日语"] by
    /// default); rendition `lang` values are codes, normalized
    /// with the same table the import path uses (import.rs's
    /// file-private `lang_code_of`, mirrored here the way the
    /// server keeps its own copy in routes_ai.rs). This list is
    /// the ONLY legal target set for language marking — the
    /// same list #105's language modules are built from.
    pub(crate) fn configured_lang_codes(&self) -> Vec<String> {
        let raw = self
            .get_setting("languages")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_else(|| vec!["中文".into(), "英语".into(), "日语".into()]);
        let mut codes: Vec<String> = Vec::new();
        for name in &raw {
            let code = match name.trim() {
                "中文" | "简体中文" => "zh".to_string(),
                "英语" | "英文" => "en".to_string(),
                "日语" | "日文" => "ja".to_string(),
                other => other.to_string(),
            };
            if !code.is_empty() && !codes.contains(&code) {
                codes.push(code);
            }
        }
        codes
    }

    /// Language marking, per-version form (user ruling
    /// 2026-12-03, superseding the 2026-12-01 whole-line
    /// form): relabel ONE version's language. The language
    /// truth lives on the version row — #105's language
    /// modules, the page-binding attribution defaults, the
    /// #31 grouping and the export/cover line choices all
    /// derive a version's language from its own `lang`, so
    /// the relabel moves exactly this version and nothing
    /// else: sibling versions of the same rendition keep
    /// their languages. There is deliberately NO collision
    /// refusal (the whole-line form's same-form clash check
    /// died with it): two versions of one form may carry the
    /// same language — a "language line" is a read-time
    /// grouping by (form, lang), not a storage constraint,
    /// and derivations that need one representative of a
    /// language take the group's in-use / newest version.
    /// Refusal: a target outside the configured list (the
    /// marking caliber's standing rule).
    pub fn set_version_language(
        &self,
        version_id: &str,
        new_lang: &str,
    ) -> SResult<VersionRec> {
        let target = new_lang.trim().to_string();
        let codes = self.configured_lang_codes();
        if !codes.iter().any(|c| c == &target) {
            return Err(format!(
                "目标语言不在内容语言清单中（当前清单：{}）",
                codes.join("、")
            ));
        }
        let ver = self.get_version(version_id)?;
        if ver.lang == target {
            return Ok(ver);
        }
        self.conn
            .execute(
                "UPDATE versions SET lang=?2 WHERE id=?1",
                params![version_id, target],
            )
            .map_err(db_err)?;
        self.get_version(version_id)
    }

    /// Language marking, subset form (user ruling 2026-12-01,
    /// 16:34 expansion): move (or copy) SOME pages of one
    /// version into the unit's rendition line for another
    /// language, where they land in that line's working draft.
    /// - The target line is the unit's rendition of the SAME
    ///   form in the target language: an existing line is
    ///   reused — its working draft, seeded from its head when
    ///   it has none (when seeding is refused because the line
    ///   has no published head, the newest draft serves as the
    ///   working surface) — and a second line of one form ×
    ///   language is never born here; without a line, one is
    ///   created with a working draft holding exactly the
    ///   moved pages (seed_working_draft's row shape).
    /// - Per-version language model (user ruling 2026-12-03):
    ///   the SOURCE language is the source VERSION's own lang
    ///   (its rendition's birth language only as the empty-
    ///   stamp fallback), and the receiving surface must
    ///   itself speak the target language: a working draft
    ///   follows the language of the version it was seeded
    ///   from, so a surface holding ANOTHER language never
    ///   absorbs the pages — they birth a new (unnumbered)
    ///   draft stamped with the target language in the same
    ///   line instead (decision point 5), neither mixed into
    ///   the foreign-language draft nor refused.
    /// - A DRAFT / WORKING source gives its pages up (a move,
    ///   through the governed `remove_draft_pages`, bindings
    ///   remapped by its discipline); a PUBLISHED source keeps
    ///   them (a copy — published history is never rewritten).
    /// - Taking EVERY page is refused: that is the version
    ///   relabel's job (`set_version_language` — mark the
    ///   version card itself), and the remove path's own
    ///   never-empty guard backs it.
    /// Everything byte-facing is built BEFORE any row is
    /// touched (the draft-edit discipline): both the moved and
    /// the surviving fragments are reassembled up front, and a
    /// failure after the source removal re-inserts the pages
    /// into the source before the error surfaces.
    pub fn move_pages_to_language(
        &self,
        unit_id: &str,
        from_version_id: &str,
        page_ids: &[String],
        target_lang: &str,
        author: &str,
    ) -> SResult<LangMoveOutcome> {
        let target = target_lang.trim().to_string();
        let codes = self.configured_lang_codes();
        if !codes.iter().any(|c| c == &target) {
            return Err(format!(
                "目标语言不在内容语言清单中（当前清单：{}）",
                codes.join("、")
            ));
        }
        let src = self.get_version(from_version_id)?;
        let src_rend = self.get_rendition(&src.rendition_id)?;
        if src_rend.unit_id != unit_id {
            return Err("版本不属于该内容块".into());
        }
        // The source language is the source VERSION's own
        // lang (per-version language model, user ruling
        // 2026-12-03); the rendition's birth language is
        // only the fallback for an unstamped row.
        let src_lang = if src.lang.is_empty() {
            src_rend.lang.clone()
        } else {
            src.lang.clone()
        };
        if src_lang == target {
            return Err(format!(
                "所选页已是{}，未改动",
                crate::store::badge_lang_name(&target)
            ));
        }
        if !matches!(src.status.as_str(), "draft" | "working" | "normal") {
            return Err("该版本不可标记页面".into());
        }
        // Occurrence-stable resolution of the picked set (the
        // remove path's discipline): an id the version does
        // not hold refuses the whole move, untouched.
        let cur: Vec<String> = src.pages.iter().map(|p| p.id.clone()).collect();
        if cur.iter().any(|id| id.is_empty()) {
            return Err("该版本的页面尚未实体化，无法标记".into());
        }
        let mut used = vec![false; cur.len()];
        let mut picked: Vec<usize> = Vec::with_capacity(page_ids.len());
        for id in page_ids {
            match cur.iter().enumerate().find(|(i, c)| !used[*i] && *c == id) {
                Some((i, _)) => {
                    used[i] = true;
                    picked.push(i);
                }
                None => return Err("页序与版本页面不一致，请刷新后重试".into()),
            }
        }
        if picked.is_empty() {
            return Err("未选择页面".into());
        }
        if picked.len() >= cur.len() {
            return Err("所选页是该版本的全部页面，请直接对该版本卡标记语言".into());
        }
        picked.sort_unstable();
        let moving = src.status == "draft" || src.status == "working";
        // Build BOTH fragments before touching any row: the
        // moved pages' (the insert payload) and, for a move,
        // the survivors' (the remove path rebuilds exactly
        // this; a failure here refuses with everything intact).
        let singles = self.version_page_packages(&src)?;
        if singles.len() != cur.len() {
            return Err("版本页面组包数量不一致，无法标记".into());
        }
        let moved_pkgs: Vec<Package> =
            picked.iter().map(|&old| singles[old].clone()).collect();
        let frag_bytes = crate::pptx::reassemble(&moved_pkgs)?.to_bytes()?;
        if moving {
            let keep: Vec<Package> = (0..cur.len())
                .filter(|i| !picked.contains(i))
                .map(|i| singles[i].clone())
                .collect();
            crate::pptx::reassemble(&keep)?;
        }
        let moved_pages: Vec<PageInfo> =
            picked.iter().map(|&old| src.pages[old].clone()).collect();
        let moved_scripts: Vec<String> = picked
            .iter()
            .map(|&old| src.scripts.get(old).cloned().unwrap_or_default())
            .collect();
        let moved_ids: Vec<String> = moved_pages.iter().map(|p| p.id.clone()).collect();
        // Resolve the target line and, for an existing line,
        // its working surface — reads and the seed only; the
        // newborn line's rows are written in the mutation
        // phase below, after the source removal, so a refused
        // move births nothing.
        let existing = self
            .list_renditions(unit_id)?
            .into_iter()
            .find(|r| r.form == src_rend.form && r.lang == target);
        let existing_surface = match &existing {
            Some(r) => {
                let w = match self.working_version(&r.id)? {
                    Some(w) => Some(w),
                    None => match self.seed_working_draft(&r.id, author) {
                        Ok(w) => Some(w),
                        Err(_) => self
                            .list_versions(&r.id)?
                            .into_iter()
                            .filter(|v| v.status == "draft")
                            .max_by_key(|v| v.created_ms),
                    },
                };
                Some(w.ok_or_else(|| {
                    "目标语言版本线没有可用的工作版本，未改动".to_string()
                })?)
            }
            None => None,
        };
        // Language-conflict plan (per-version language
        // model, user ruling 2026-12-03, decision point 5):
        // the resolved surface receives the pages in place
        // only when it speaks the target language itself — a
        // working draft follows its seed source's language,
        // so a surface holding ANOTHER language must not
        // absorb them. On conflict the pages birth a new
        // draft in the target line instead; only its basis
        // is planned here, still in the pre-mutation phase —
        // drafts carry no number (user ruling 2026-12-03),
        // so there is nothing to reserve: the basis is the
        // target line's latest row's basis (any head,
        // numbered or not), or the unit's current revision
        // on an empty line. The birth goes through
        // insert_draft_from_pages, whose birth stamp is the
        // rendition's lang — and this line's birth language
        // IS the target.
        let conflict_birth: Option<i64> = match (&existing, &existing_surface) {
            (Some(r), Some(w)) => {
                let surface_lang = if w.lang.is_empty() {
                    &r.lang
                } else {
                    &w.lang
                };
                if surface_lang == &target {
                    None
                } else {
                    let basis = match self.latest_version(&r.id)? {
                        Some(head) => head.basis_revision,
                        None => self.get_unit(unit_id)?.current_revision,
                    };
                    Some(basis)
                }
            }
            _ => None,
        };
        // Mutations, in an order whose every step was
        // pre-validated above: a move takes the pages out of
        // the source first (the remove path re-checks the same
        // invariants), then lands them in the target; if the
        // landing fails, the pages go back into the source
        // before the error surfaces, so a refused move never
        // strands pages between lines.
        if moving {
            self.remove_draft_pages(&src.id, &moved_ids)?;
        }
        let landed = match (&existing, &existing_surface) {
            (Some(r), Some(w)) if conflict_birth.is_none() => self
                .insert_draft_pages(&w.id, w.pages.len(), &frag_bytes)
                .map(|v| (r.id.clone(), v)),
            (Some(r), Some(_)) => {
                let basis_revision =
                    conflict_birth.expect("conflict implies a birth plan");
                let texts: Vec<String> = moved_pkgs
                    .iter()
                    .map(|pkg| -> String {
                        crate::pptx::slides(pkg)
                            .ok()
                            .and_then(|ss| ss.into_iter().next())
                            .and_then(|s| pkg.get_text(&s.part).ok())
                            .map(|xml| crate::text::slide_full_text(&xml))
                            .unwrap_or_default()
                    })
                    .collect();
                self.insert_draft_from_pages(
                    &r.id,
                    basis_revision,
                    author,
                    "标记语言迁入的页（目标线草稿为异语言，另起草稿）",
                    &moved_pages,
                    &texts,
                    &moved_scripts,
                    &frag_bytes,
                )
                .map(|v| (r.id.clone(), v))
            }
            _ => {
                let r = self.get_or_create_rendition(unit_id, &src_rend.form, &target)?;
                let texts: Vec<String> = moved_pkgs
                    .iter()
                    .map(|pkg| -> String {
                        crate::pptx::slides(pkg)
                            .ok()
                            .and_then(|ss| ss.into_iter().next())
                            .and_then(|s| pkg.get_text(&s.part).ok())
                            .map(|xml| crate::text::slide_full_text(&xml))
                            .unwrap_or_default()
                    })
                    .collect();
                let hash = self.file_put(&frag_bytes)?;
                let id = new_id("ver");
                self.conn
                    .execute(
                        "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, lang) VALUES(?1,?2,'',-1,-1,-1,?3,?4,'',?5,?6,?7,?8,?9,'working',?10,?11)",
                        params![
                            id,
                            r.id,
                            src.basis_revision,
                            author,
                            now_ms(),
                            hash,
                            moved_pages.len() as i64,
                            serde_json::to_string(&moved_pages).unwrap_or_default(),
                            texts.join("\n"),
                            serde_json::to_string(&moved_scripts).unwrap_or_default(),
                            // Birth language stamp: the newborn
                            // line's working draft speaks the
                            // target language it was born for.
                            target.clone()
                        ],
                    )
                    .map_err(db_err)?;
                self.get_version(&id).map(|v| (r.id.clone(), v))
            }
        };
        match landed {
            Ok((rendition_id, v)) => Ok(LangMoveOutcome {
                rendition_id,
                version_id: v.id.clone(),
                copied: !moving,
                moved: moved_pages.len(),
            }),
            Err(e) => {
                if moving {
                    let _ = self.insert_draft_pages(
                        &src.id,
                        picked[0],
                        &frag_bytes,
                    );
                }
                Err(e)
            }
        }
    }

    /// The header status badges of a unit, derived at assembly
    /// (the prototype's real.status): the head rendition's
    /// published freshness, multi-form availability, and
    /// per-language staleness against the unit's current
    /// revision. Returns (kind, text) with kind "ok" | "warn".
    /// The prototype's 编辑中 badge has no state source in the
    /// client (no external-editor session is tracked) and is
    /// deliberately not fabricated here.
    pub fn unit_status_badges(&self, unit_id: &str) -> SResult<Vec<(String, String)>> {
        let unit = self.get_unit(unit_id)?;
        let rends = self.list_renditions(unit_id)?;
        let mut out: Vec<(String, String)> = Vec::new();
        if let Some(head) = rends.first() {
            if let Some(latest) = self.latest_version(&head.id)? {
                if latest.status == "normal" {
                    out.push(("ok".to_string(), "最新版".to_string()));
                }
            }
        }
        let mut forms: Vec<&str> = Vec::new();
        for r in &rends {
            if !forms.contains(&r.form.as_str()) {
                forms.push(r.form.as_str());
            }
        }
        if forms.len() > 1 {
            out.push(("warn".to_string(), "形态可选".to_string()));
        }
        for (idx, r) in rends.iter().enumerate() {
            if idx == 0 {
                continue;
            }
            if let Some(latest) = self.latest_version(&r.id)? {
                if latest.basis_revision < unit.current_revision {
                    if r.lang == "bi" {
                        out.push(("warn".to_string(), "双语待同步".to_string()));
                    } else {
                        out.push((
                            "warn".to_string(),
                            format!("内容过期 · {}版待更新", badge_lang_name(&r.lang)),
                        ));
                    }
                }
            }
        }
        Ok(out)
    }

    /// The governed page-reorder entry (the #101 wall drag):
    /// a draft or working version reorders in place; a
    /// PUBLISHED version's drag first seeds the unnumbered
    /// working draft from it and lands the new order there —
    /// published history is never rewritten (user ruling
    /// 2026-11-25: drag on any version, the result is a new
    /// version — here, the unnumbered draft awaiting its
    /// number). Returns the version that now holds the order.
    pub fn reorder_version_pages(
        &self,
        version_id: &str,
        page_ids: &[String],
        author: &str,
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        match ver.status.as_str() {
            "draft" | "working" => self.reorder_draft_pages(version_id, page_ids),
            "normal" => {
                let w = self.seed_working_draft(&ver.rendition_id, author)?;
                self.reorder_draft_pages(&w.id, page_ids)
            }
            _ => Err("该版本不可调整页序".into()),
        }
    }

    /// Insert the pages of `fragment` into a DRAFT version's
    /// page sequence at `at` (clamped to the sequence; the
    /// paste channel's landing, phase 1 of the paste/insert
    /// plan). The draft is the working copy, so — like
    /// `reorder_draft_pages` — the edit lands on the version
    /// row itself and never bumps a version; published history
    /// goes through the governed entry below. The incoming
    /// pages are entity-ized exactly the way an insert builds
    /// them (split + `register_page`, unchanged pages
    /// re-registering to their existing entities), the stored
    /// fragment is rebuilt from the page packages in the new
    /// order through `pptx::reassemble`, and binding slots at
    /// or after the insertion point shift by the inserted
    /// count. Everything is built BEFORE the row is touched,
    /// so any failure leaves the draft untouched.
    pub fn insert_draft_pages(
        &self,
        version_id: &str,
        at: usize,
        fragment: &[u8],
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        if ver.status != "draft" && ver.status != "working" {
            return Err("只有草稿版本可以插入页面".into());
        }
        if ver.pages.iter().any(|p| p.id.is_empty()) {
            return Err("该草稿的页面尚未实体化，无法插入页面".into());
        }
        let pkg = Package::load(fragment)?;
        let slide_refs = crate::pptx::slides(&pkg)?;
        if slide_refs.is_empty() {
            return Err("片段里没有页面".into());
        }
        let singles = crate::pptx::split(&pkg)?;
        if singles.len() != slide_refs.len() {
            return Err("片段拆页数量不一致，无法插入".into());
        }
        // Entity-ize the incoming pages: same discipline as
        // insert_version — a partial registration failure keeps
        // the insert (the failed pages stay id-less and read
        // through the fragment) but is reported; total failure
        // refuses, because the inserted stretch would be
        // unaddressable.
        let mut new_pages: Vec<PageInfo> = Vec::with_capacity(slide_refs.len());
        let mut new_scripts: Vec<String> = Vec::with_capacity(slide_refs.len());
        let mut entity_failures = 0usize;
        for (i, s) in slide_refs.iter().enumerate() {
            let xml = pkg.get_text(&s.part)?;
            let mut page = PageInfo {
                id: String::new(),
                fp: s.fingerprint.clone(),
                title: slide_title(&xml),
                desc: slide_desc(&xml),
            };
            match singles[i]
                .to_bytes()
                .and_then(|b| self.register_page(&page.fp, &page.title, &page.desc, &b))
            {
                Ok(rec) => page.id = rec.id,
                Err(_) => entity_failures += 1,
            }
            new_scripts.push(crate::text::notes_text(&pkg, &s.part));
            new_pages.push(page);
        }
        if entity_failures == new_pages.len() {
            return Err("页面实体登记全部失败，草稿未改动".into());
        }
        if entity_failures > 0 {
            eprintln!(
                "insert_draft_pages: {entity_failures}/{} pages failed entity registration (version {version_id})",
                new_pages.len()
            );
        }
        let at = at.min(ver.pages.len());
        let inserted = new_pages.len();
        // Rebuild the fragment in the spliced order BEFORE
        // touching the row (the reorder path's discipline).
        let cur_singles = self.version_page_packages(&ver)?;
        if cur_singles.len() != ver.pages.len() {
            return Err("草稿页面组包数量不一致，无法插入页面".into());
        }
        let mut ordered: Vec<Package> = Vec::with_capacity(cur_singles.len() + inserted);
        ordered.extend(cur_singles[..at].iter().cloned());
        ordered.extend(singles.iter().cloned());
        ordered.extend(cur_singles[at..].iter().cloned());
        let frag = crate::pptx::reassemble(&ordered)?;
        let hash = self.file_put(&frag.to_bytes()?)?;
        let mut pages: Vec<PageInfo> = Vec::with_capacity(ver.pages.len() + inserted);
        pages.extend(ver.pages[..at].iter().cloned());
        pages.extend(new_pages);
        pages.extend(ver.pages[at..].iter().cloned());
        let mut scripts: Vec<String> = Vec::with_capacity(ver.scripts.len() + inserted);
        scripts.extend(
            ver.scripts[..at.min(ver.scripts.len())]
                .iter()
                .cloned(),
        );
        scripts.extend(new_scripts);
        scripts.extend(
            ver.scripts[at.min(ver.scripts.len())..]
                .iter()
                .cloned(),
        );
        // text_all rebuilt like the reorder path: only when
        // every page re-reads cleanly, else the stored
        // concatenation stays (search is order-insensitive).
        let text_all = ordered
            .iter()
            .map(|pkg| -> Option<String> {
                let slide = crate::pptx::slides(pkg).ok()?.into_iter().next()?;
                let xml = pkg.get_text(&slide.part).ok()?;
                Some(crate::text::slide_full_text(&xml))
            })
            .collect::<Option<Vec<_>>>()
            .map(|texts| texts.join("\n"));
        let pages_json = serde_json::to_string(&pages).unwrap_or_default();
        let scripts_json = serde_json::to_string(&scripts).unwrap_or_default();
        match text_all {
            Some(text_all) => {
                self.conn
                    .execute(
                        "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, text_all=?5, page_count=?6 WHERE id=?1",
                        params![version_id, pages_json, scripts_json, hash, text_all, pages.len() as i64],
                    )
                    .map_err(db_err)?;
            }
            None => {
                self.conn
                    .execute(
                        "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, page_count=?5 WHERE id=?1",
                        params![version_id, pages_json, scripts_json, hash, pages.len() as i64],
                    )
                    .map_err(db_err)?;
            }
        }
        // Binding slots addressing pages at or after the
        // insertion point follow the splice (their page-id
        // columns already name the pages and do not change);
        // a missing mark's to_slot = -1 addresses no page and
        // never satisfies the >= at test.
        let rend = self.get_rendition(&ver.rendition_id)?;
        let shift = inserted as i64;
        let at_i = at as i64;
        for b in self.list_page_bindings(&rend.unit_id)? {
            let from_slot = if b.from_version_id == version_id && b.from_slot >= at_i {
                b.from_slot + shift
            } else {
                b.from_slot
            };
            let to_slot = if b.to_version_id == version_id && b.to_slot >= at_i {
                b.to_slot + shift
            } else {
                b.to_slot
            };
            if from_slot != b.from_slot || to_slot != b.to_slot {
                self.conn
                    .execute(
                        "UPDATE page_bindings SET from_slot=?2, to_slot=?3 WHERE id=?1",
                        params![b.id, from_slot, to_slot],
                    )
                    .map_err(db_err)?;
            }
        }
        self.get_version(version_id)
    }

    /// The governed page-insert entry (the #101 paste
    /// landing): a draft or working version inserts in place;
    /// a PUBLISHED version's insert first seeds the unnumbered
    /// working draft from it and lands the pages there —
    /// published history is never rewritten (the reorder
    /// entry's rule, user ruling 2026-11-25, carried to
    /// inserts). Returns the version that now holds the pages.
    pub fn insert_version_pages(
        &self,
        version_id: &str,
        at: usize,
        fragment: &[u8],
        author: &str,
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        match ver.status.as_str() {
            "draft" | "working" => self.insert_draft_pages(version_id, at, fragment),
            "normal" => {
                let w = self.seed_working_draft(&ver.rendition_id, author)?;
                self.insert_draft_pages(&w.id, at, fragment)
            }
            _ => Err("该版本不可插入页面".into()),
        }
    }

    // ---------- version tags (collaborative tagging, spec §3.6) ----------

    pub fn add_version_tag(
        &self,
        version_id: &str,
        dim: &str,
        value: &str,
        strength: &str,
        author: &str,
    ) -> SResult<VerTagRec> {
        let id = new_id("vtg");
        self.conn
            .execute(
                "INSERT INTO version_tags(id, version_id, dim, value, strength, author) VALUES(?1,?2,?3,?4,?5,?6)",
                params![id, version_id, dim, value, strength, author],
            )
            .map_err(db_err)?;
        Ok(VerTagRec {
            id,
            version_id: version_id.into(),
            dim: dim.into(),
            value: value.into(),
            strength: strength.into(),
            author: author.into(),
        })
    }

    pub fn list_version_tags(&self, version_id: &str) -> SResult<Vec<VerTagRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, version_id, dim, value, strength, author FROM version_tags WHERE version_id=?1")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![version_id], |r| {
                Ok(VerTagRec {
                    id: r.get(0)?,
                    version_id: r.get(1)?,
                    dim: r.get(2)?,
                    value: r.get(3)?,
                    strength: r.get(4)?,
                    author: r.get(5)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    // ---------- page bindings (§3.12 language binding) ----------

    /// The language attribution a NEW binding to a page of
    /// `version_id` is filed under (merge-by-language
    /// foundation, user ruling 2026-12-02): the bound page's
    /// own language at creation time, code-normalized. Per
    /// the language-per-version model (user ruling
    /// 2026-12-03) that is the VERSION's own stamped
    /// language; its rendition's birth language only stands
    /// in while the stamp is empty — the same precedence the
    /// bound-language digest resolves by. An unset language
    /// is Chinese by the standing default; an unresolvable
    /// version yields the same default (the callers validate
    /// the version right after anyway).
    pub(crate) fn binding_lang_of(&self, version_id: &str) -> String {
        let code = self
            .get_version(version_id)
            .ok()
            .and_then(|v| {
                if v.lang.is_empty() {
                    self.get_rendition(&v.rendition_id)
                        .ok()
                        .map(|r| crate::store::lang_code_of(&r.lang))
                } else {
                    Some(crate::store::lang_code_of(&v.lang))
                }
            })
            .unwrap_or_default();
        if code.is_empty() {
            "zh".to_string()
        } else {
            code
        }
    }

    /// Bind one page (slot) of one version of a unit to a page of another
    /// version of the SAME unit — the per-page language correspondence.
    /// 1-to-many is allowed in both directions. Idempotent per tuple.
    pub fn add_page_binding(
        &self,
        unit_id: &str,
        from_version_id: &str,
        from_slot: i64,
        to_version_id: &str,
        to_slot: i64,
        kind: &str,
        author: &str,
    ) -> SResult<PageBindingRec> {
        // both versions must belong to renditions of this unit
        for vid in [from_version_id, to_version_id] {
            let v = self.get_version(vid)?;
            let r = self.get_rendition(&v.rendition_id)?;
            if r.unit_id != unit_id {
                return Err("版本不属于该内容块".into());
            }
            // A "missing" mark (#101 bind panel: 标缺译 / 无对应页)
            // names a target version but no target page: it is the
            // one row allowed to carry to_slot = -1. Its to_page_id
            // resolves to "" (page_id_at below), which the read
            // paths treat as "no page", never as a real binding.
            let missing_mark = kind == "missing" && to_slot == -1;
            if from_slot < 0 || (to_slot < 0 && !missing_mark) {
                return Err("页位不能为负".into());
            }
        }
        let existing = self.list_page_bindings(unit_id)?.into_iter().find(|b| {
            b.from_version_id == from_version_id
                && b.from_slot == from_slot
                && b.to_version_id == to_version_id
                && b.to_slot == to_slot
        });
        if let Some(b) = existing {
            return Ok(b);
        }
        // Page-id addressing: resolve both slots to the page
        // entities they name in their (immutable) versions.
        let page_id_at = |vid: &str, slot: i64| -> String {
            if slot < 0 {
                return String::new();
            }
            self.get_version(vid)
                .ok()
                .and_then(|v| v.pages.get(slot as usize).map(|p| p.id.clone()))
                .unwrap_or_default()
        };
        let rec = PageBindingRec {
            id: new_id("bnd"),
            unit_id: unit_id.into(),
            from_version_id: from_version_id.into(),
            from_slot,
            to_version_id: to_version_id.into(),
            to_slot,
            kind: kind.into(),
            author: author.into(),
            created_ms: now_ms(),
            from_page_id: page_id_at(from_version_id, from_slot),
            to_page_id: page_id_at(to_version_id, to_slot),
            lang: self.binding_lang_of(to_version_id),
            sort: 0,
        };
        self.conn
            .execute(
                "INSERT INTO page_bindings(id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                params![
                    rec.id,
                    rec.unit_id,
                    rec.from_version_id,
                    rec.from_slot,
                    rec.to_version_id,
                    rec.to_slot,
                    rec.kind,
                    rec.author,
                    rec.created_ms,
                    rec.from_page_id,
                    rec.to_page_id,
                    rec.lang,
                    rec.sort
                ],
            )
            .map_err(db_err)?;
        Ok(rec)
    }

    /// Cross-unit page binding (#105 language modules phase 2,
    /// plan A): bind one page (slot) of a version of THIS unit
    /// to a page of a version of ANOTHER unit — the cross-source
    /// correspondence the #105 drawer creates (a page from
    /// another content block, or a page-wall single-page unit).
    /// The row is owned by the SOURCE unit (`unit_id` names it,
    /// so list/delete keep their existing per-unit shape) and
    /// carries kind "manual".
    ///
    /// Controlled branch, deliberately narrower than
    /// `add_page_binding` in one way and wider in another:
    /// wider — the target version may live in a different unit;
    /// narrower — the caller MUST name the target page entity
    /// (`to_page_id`) and the core verifies it is exactly the
    /// page sitting at (to_version_id, to_slot), so a stale
    /// picker snapshot can never bind the wrong page. Versions
    /// are immutable, so the (version, slot) snapshot in the row
    /// stays true forever; relocation across versions (the
    /// target rendition's newer latest) is a read-side concern
    /// resolved by page id. No occupation rule: a cross-unit
    /// target page may serve many source pages (a shared
    /// reference, not an exclusive pairing), and no row is ever
    /// displaced by a cross bind. Idempotent per tuple, like
    /// `add_page_binding`.
    pub fn add_cross_page_binding(
        &self,
        unit_id: &str,
        from_version_id: &str,
        from_slot: i64,
        to_version_id: &str,
        to_slot: i64,
        to_page_id: &str,
        author: &str,
    ) -> SResult<PageBindingRec> {
        if to_page_id.is_empty() {
            return Err("跨块绑定必须指定目标页".into());
        }
        if from_slot < 0 || to_slot < 0 {
            return Err("页位不能为负".into());
        }
        // The source version must belong to the row's owner.
        let from_rendition = {
            let v = self.get_version(from_version_id)?;
            self.get_rendition(&v.rendition_id)?
        };
        if from_rendition.unit_id != unit_id {
            return Err("版本不属于该内容块".into());
        }
        // The target version must belong to a DIFFERENT unit —
        // same-unit correspondence keeps the exclusive
        // `add_page_binding` path and its occupation semantics.
        let to_rendition = {
            let v = self.get_version(to_version_id)?;
            self.get_rendition(&v.rendition_id)?
        };
        if to_rendition.unit_id == unit_id {
            return Err("同块绑定请走逐页绑定".into());
        }
        // Page-id addressing, the same resolution
        // `add_page_binding` performs — plus the cross branch's
        // entity check on the target side.
        let page_id_at = |vid: &str, slot: i64| -> String {
            if slot < 0 {
                return String::new();
            }
            self.get_version(vid)
                .ok()
                .and_then(|v| v.pages.get(slot as usize).map(|p| p.id.clone()))
                .unwrap_or_default()
        };
        let from_page_id = page_id_at(from_version_id, from_slot);
        if from_page_id.is_empty() {
            return Err("源页位不存在".into());
        }
        let actual_to_page_id = page_id_at(to_version_id, to_slot);
        if actual_to_page_id.is_empty() {
            return Err("目标页位不存在".into());
        }
        if actual_to_page_id != to_page_id {
            return Err("目标页与页位不一致".into());
        }
        let existing = self.list_page_bindings(unit_id)?.into_iter().find(|b| {
            b.from_version_id == from_version_id
                && b.from_slot == from_slot
                && b.to_version_id == to_version_id
                && b.to_slot == to_slot
        });
        if let Some(b) = existing {
            return Ok(b);
        }
        let rec = PageBindingRec {
            id: new_id("bnd"),
            unit_id: unit_id.into(),
            from_version_id: from_version_id.into(),
            from_slot,
            to_version_id: to_version_id.into(),
            to_slot,
            kind: "manual".into(),
            author: author.into(),
            created_ms: now_ms(),
            from_page_id,
            to_page_id: to_page_id.into(),
            lang: self.binding_lang_of(to_version_id),
            sort: 0,
        };
        self.conn
            .execute(
                "INSERT INTO page_bindings(id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                params![
                    rec.id,
                    rec.unit_id,
                    rec.from_version_id,
                    rec.from_slot,
                    rec.to_version_id,
                    rec.to_slot,
                    rec.kind,
                    rec.author,
                    rec.created_ms,
                    rec.from_page_id,
                    rec.to_page_id,
                    rec.lang,
                    rec.sort
                ],
            )
            .map_err(db_err)?;
        Ok(rec)
    }

    /// The binding group of one unit (card-drag direct
    /// binding, user ruling 2026-12-03): every unit joined
    /// to it by page-binding rows — the unit-level
    /// connected component over the same edges the version
    /// wall's binding collapse reads (a row links the units
    /// owning its two endpoint versions; a
    /// missing-translation mark or a page-less row is not
    /// a link). Discovery order, the seed first. Read-only:
    /// membership is recomputed from the standing rows on
    /// every call, exactly like the collapse set, so a
    /// group is never a stored fact that can go stale.
    pub(crate) fn binding_group_units(&self, seed: &str) -> SResult<Vec<String>> {
        let mut group: Vec<String> = vec![seed.to_string()];
        let mut seen: HashSet<String> = group.iter().cloned().collect();
        let mut frontier: Vec<String> = vec![seed.to_string()];
        while let Some(unit_id) = frontier.pop() {
            for row in self.list_related_page_bindings(&unit_id)? {
                if row.kind == "missing" || row.to_slot < 0 || row.to_page_id.is_empty() {
                    continue;
                }
                for vid in [&row.from_version_id, &row.to_version_id] {
                    if vid.is_empty() {
                        continue;
                    }
                    let Ok(ver) = self.get_version(vid) else {
                        continue;
                    };
                    let Ok(rend) = self.get_rendition(&ver.rendition_id) else {
                        continue;
                    };
                    if seen.insert(rend.unit_id.clone()) {
                        group.push(rend.unit_id.clone());
                        frontier.push(rend.unit_id);
                    }
                }
            }
        }
        Ok(group)
    }

    /// The unit's ONE published version (status "normal")
    /// across all its renditions — the card-drag direct
    /// binding's single-card yardstick. None when the unit
    /// holds zero published versions or more than one:
    /// both stand outside the premise. Drafts of either
    /// form (numbered "draft", unnumbered "working") are
    /// not published versions and never count; a published
    /// version's pages are immutable, so the returned row
    /// is the exact pairing surface the bind writes
    /// against.
    fn single_published_version(&self, unit_id: &str) -> SResult<Option<VersionRec>> {
        let mut found: Option<VersionRec> = None;
        for rend in self.list_renditions(unit_id)? {
            for ver in self.list_versions(&rend.id)? {
                if ver.status != "normal" {
                    continue;
                }
                if found.is_some() {
                    return Ok(None);
                }
                found = Some(ver);
            }
        }
        Ok(found)
    }

    /// Card-drag direct binding (#30 card onto card, user
    /// ruling 2026-12-03): when the dragged block and the
    /// drop target share NO language and both sides are
    /// single cards, the drop binds instead of merging —
    /// the source stays exactly where it is, and the two
    /// sides' published pages pair up as reference
    /// bindings (the #31 cross-language caliber), so the
    /// target card gains the source's language labels and
    /// #105 gains its modules without one page changing
    /// homes.
    ///
    /// The premise, checked for EVERY unit of both
    /// binding groups (a bound group counts as one card,
    /// and binding into a group continues it): one unit
    /// holding exactly ONE published version across all
    /// its renditions — see `single_published_version`.
    /// Drafts of either form neither count nor take part:
    /// the pairing surface is the published versions only,
    /// and a draft's pages earn no rows. Any unit outside
    /// the premise, a trashed group member, an
    /// unmaterialized page in a pairing version, or a
    /// language the two groups SHARE (the mixed case)
    /// declines the whole gesture (`bound: false`): the
    /// caller falls back to the standing merge, byte for
    /// byte. Dragging a member of a group onto another
    /// member of the SAME group is not a decline — the
    /// pairing simply re-runs over the group and every row
    /// it would write already stands (the adds are
    /// idempotent), so it lands as a bind with no new rows.
    ///
    /// Pairing: the anchor is the target group's
    /// highest-priority-language unit (the configured
    /// language list's order; the dropped-on unit wins a
    /// tie, unit id order breaks the rest), and every
    /// source-group unit's published pages pair against
    /// the anchor's published page sequence in order —
    /// source page i takes anchor slot min(i, last), so a
    /// longer source binds its extra pages onto the
    /// anchor's last page (the #31 excess rule). Rows are
    /// filed under the anchor unit through
    /// `add_cross_page_binding` verbatim — the kind, the
    /// language attribution (the bound page's own
    /// language) and the target-entity check are that
    /// function's, not new code — and only rows this call
    /// actually created are reported (see
    /// `DragBindOutcome`). Every premise and pairing input
    /// is validated before the first row is written; the
    /// writes themselves are the cross-bind inserts the
    /// #105 drawer already performs one at a time.
    pub fn drag_bind_unit(
        &self,
        target_id: &str,
        source_id: &str,
        author: &str,
    ) -> SResult<DragBindOutcome> {
        let declined = DragBindOutcome {
            bound: false,
            anchor_unit_id: String::new(),
            anchor_version_id: String::new(),
            created: Vec::new(),
        };
        if target_id == source_id {
            return Err("不能把内容块拖到它自己上".into());
        }
        self.get_unit(target_id)?;
        self.get_unit(source_id)?;
        let src_group = self.binding_group_units(source_id)?;
        let tgt_group = self.binding_group_units(target_id)?;
        let same_group = src_group.iter().all(|u| tgt_group.contains(u))
            && tgt_group.iter().all(|u| src_group.contains(u));
        // Every unit of both groups must stand inside the
        // premise; resolve each one's pairing surface (its
        // single published version) and language once.
        let trashed_units = self.trashed_ids("unit")?;
        let mut combined: Vec<String> = Vec::new();
        for u in src_group.iter().chain(tgt_group.iter()) {
            if !combined.contains(u) {
                combined.push(u.clone());
            }
        }
        let mut surfaces: Vec<(String, VersionRec, String)> = Vec::new();
        for u in &combined {
            if trashed_units.contains(u) {
                return Ok(declined);
            }
            let Some(ver) = self.single_published_version(u)? else {
                return Ok(declined);
            };
            if ver.pages.is_empty() || ver.pages.iter().any(|p| p.id.is_empty()) {
                return Ok(declined);
            }
            let lang = self.binding_lang_of(&ver.id);
            surfaces.push((u.clone(), ver, lang));
        }
        let surface_of = |unit: &str| {
            surfaces
                .iter()
                .find(|(u, _, _)| u == unit)
                .map(|(_, v, l)| (v, l))
        };
        // Language disjointness — skipped when the two
        // sides are one group: re-pairing it is the bind
        // described above, not a merge case.
        if !same_group {
            let src_langs: HashSet<&str> = src_group
                .iter()
                .filter_map(|u| surface_of(u).map(|(_, l)| l.as_str()))
                .collect();
            let shared = tgt_group
                .iter()
                .filter_map(|u| surface_of(u).map(|(_, l)| l.as_str()))
                .any(|l| src_langs.contains(l));
            if shared {
                return Ok(declined);
            }
        }
        // The anchor: the target group's best-language
        // unit; the dropped-on unit wins a tie, then unit
        // id order keeps the choice deterministic.
        let codes = self.configured_lang_codes();
        let rank = |lang: &str| codes.iter().position(|c| c == lang).unwrap_or(usize::MAX);
        let mut anchor: Option<&(String, VersionRec, String)> = None;
        for cand in surfaces.iter().filter(|(u, _, _)| tgt_group.contains(u)) {
            let better = match anchor {
                None => true,
                Some(cur) => {
                    let (rc, ru) = (rank(&cand.2), rank(&cur.2));
                    rc < ru
                        || (rc == ru
                            && ((cand.0 == target_id && cur.0 != target_id)
                                || ((cand.0 == target_id) == (cur.0 == target_id)
                                    && cand.0 < cur.0)))
                }
            };
            if better {
                anchor = Some(cand);
            }
        }
        let (anchor_unit, anchor_ver, _) = anchor.ok_or("目标内容块暂无版本")?;
        let anchor_unit = anchor_unit.clone();
        let anchor_ver = anchor_ver.clone();
        let anchor_last = anchor_ver.pages.len() as i64 - 1;
        // The pairing plan, fully built before any write.
        let mut plan: Vec<(i64, String, i64, String)> = Vec::new();
        for u in &src_group {
            if *u == anchor_unit {
                continue;
            }
            let (ver, _) = surface_of(u).ok_or("源内容块暂无版本")?;
            for (i, page) in ver.pages.iter().enumerate() {
                let from_slot = (i as i64).min(anchor_last);
                plan.push((from_slot, ver.id.clone(), i as i64, page.id.clone()));
            }
        }
        // Rows that already stand under the anchor: the
        // adds below are idempotent per tuple, so only a
        // tuple absent here counts as created (the undo
        // discipline the #105 cross-bind flow follows —
        // its snapshot of pre-existing ids).
        let existing: HashSet<(String, i64, String, i64)> = self
            .list_page_bindings(&anchor_unit)?
            .into_iter()
            .map(|b| (b.from_version_id, b.from_slot, b.to_version_id, b.to_slot))
            .collect();
        let mut created: Vec<PageBindingRec> = Vec::new();
        for (from_slot, to_ver, to_slot, to_page) in &plan {
            let rec = self.add_cross_page_binding(
                &anchor_unit,
                &anchor_ver.id,
                *from_slot,
                to_ver,
                *to_slot,
                to_page,
                author,
            )?;
            if !existing.contains(&(
                rec.from_version_id.clone(),
                rec.from_slot,
                rec.to_version_id.clone(),
                rec.to_slot,
            )) {
                created.push(rec);
            }
        }
        Ok(DragBindOutcome {
            bound: true,
            anchor_unit_id: anchor_unit,
            anchor_version_id: anchor_ver.id.clone(),
            created,
        })
    }

    /// The binding group of one unit, for callers outside
    /// the store's binding section (the mixed card-drag
    /// split in `store_notify` and the client's undo
    /// pre-image capture, which must snapshot every member
    /// of the dragged card's group before the gesture
    /// lands): the seed unit first, then every unit joined
    /// to it by page-binding rows — see
    /// `binding_group_units`.
    pub fn binding_group_of(&self, unit_id: &str) -> SResult<Vec<String>> {
        self.binding_group_units(unit_id)
    }

    pub fn list_page_bindings(&self, unit_id: &str) -> SResult<Vec<PageBindingRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort FROM page_bindings WHERE unit_id=?1 ORDER BY created_ms")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![unit_id], |r| {
                Ok(PageBindingRec {
                    id: r.get(0)?,
                    unit_id: r.get(1)?,
                    from_version_id: r.get(2)?,
                    from_slot: r.get(3)?,
                    to_version_id: r.get(4)?,
                    to_slot: r.get(5)?,
                    kind: r.get(6)?,
                    author: r.get(7)?,
                    created_ms: r.get(8)?,
                    from_page_id: r.get(9)?,
                    to_page_id: r.get(10)?,
                    lang: r.get(11)?,
                    sort: r.get(12)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Every binding row that CONCERNS one unit: the rows it
    /// owns (list_page_bindings) plus the rows owned by other
    /// units that name one of this unit's versions at either
    /// end. A cross-unit binding is filed under its SOURCE
    /// unit, so the target unit's own list never shows it and
    /// the target's faces read as if the link did not exist.
    /// This is the read the label surfaces consume — the
    /// target unit's page cards, version cards and the
    /// bound-language digest all read both directions of a
    /// link. READ EXPANSION ONLY: writes stay scoped to the
    /// owning unit (delete_page_binding / set_page_binding_lang
    /// match the owner in their WHERE, the add paths file new
    /// rows under the acting unit), so a foreign row surfaced
    /// here can be displayed but never mutated through this
    /// unit. Internal write-side consumers keep reading
    /// list_page_bindings (owned rows) exactly as before.
    pub fn list_related_page_bindings(
        &self,
        unit_id: &str,
    ) -> SResult<Vec<PageBindingRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort FROM page_bindings WHERE unit_id=?1 OR from_version_id IN (SELECT v.id FROM versions v JOIN renditions r ON r.id=v.rendition_id WHERE r.unit_id=?1) OR to_version_id IN (SELECT v.id FROM versions v JOIN renditions r ON r.id=v.rendition_id WHERE r.unit_id=?1) ORDER BY created_ms")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![unit_id], |r| {
                Ok(PageBindingRec {
                    id: r.get(0)?,
                    unit_id: r.get(1)?,
                    from_version_id: r.get(2)?,
                    from_slot: r.get(3)?,
                    to_version_id: r.get(4)?,
                    to_slot: r.get(5)?,
                    kind: r.get(6)?,
                    author: r.get(7)?,
                    created_ms: r.get(8)?,
                    from_page_id: r.get(9)?,
                    to_page_id: r.get(10)?,
                    lang: r.get(11)?,
                    sort: r.get(12)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// The bound-language digest of one unit (user ruling
    /// 2026-12-02: language labels follow bindings — a label
    /// shows for a language only when a page is bound in it):
    /// for every version of the unit, the OTHER languages
    /// its pages are bound to. Attribution runs by PAGE
    /// ENTITY (verlabel round 2): a row is filed under the
    /// anchor version of its filing moment and never
    /// migrates when a successor version is published, so
    /// keying the digest by the rows' version ids lost the
    /// labels on every seed and successor card; a version
    /// wears a row when either end's page entity sits in
    /// its page list, and an end whose row carries no page
    /// id keeps the version-id attribution, restricted to
    /// this unit's versions (a foreign end earns its entry
    /// in its own unit's digest by the same rule). Both
    /// directions of each row count (a binding links the pair
    /// whichever end the row was written from); missing-
    /// translation marks (kind = "missing", to_slot = -1) are
    /// not bindings and never contribute. Each language
    /// appears once per version, in binding-creation order
    /// (list_related_page_bindings' created_ms order). The
    /// row set is the RELATED one: a cross-unit binding is
    /// filed under its source unit, and the target unit's
    /// digest must still name the target's versions — with
    /// owned rows only, the target side of every cross-unit
    /// link was missing here just as it was on the faces.
    /// Rides both unit_json payloads as `bound_langs`, so
    /// surfaces that never fetch per-unit bindings (the #30
    /// wall card) read the same sets the #31 faces compute
    /// from the rows. The forward language read matches the
    /// client's, including the verlabel round 3 stamp rule:
    /// a row stamp equal to the anchor version's own current
    /// language counts as unstamped (a frozen batch45
    /// backfill value) and the far version's current
    /// language is resolved live; #105's grouping read
    /// (binding_group_lang) is a different read and keeps
    /// trusting the stamp as filed.
    pub fn bound_langs_by_version(
        &self,
        unit_id: &str,
    ) -> SResult<Vec<(String, Vec<String>)>> {
        let rows = self.list_related_page_bindings(unit_id)?;
        // This unit's versions keyed by the page entities
        // they hold — the yardstick of the page-entity
        // attribution described above.
        let mut page_owners: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        let mut unit_versions: Vec<String> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT v.id FROM versions v JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id=?1")
                .map_err(db_err)?;
            let ids = stmt
                .query_map(params![unit_id], |r| r.get::<_, String>(0))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            drop(stmt);
            for vid in ids {
                if let Ok(v) = self.get_version(&vid) {
                    for p in &v.pages {
                        if !p.id.is_empty() {
                            page_owners
                                .entry(p.id.clone())
                                .or_default()
                                .push(vid.clone());
                        }
                    }
                }
                unit_versions.push(vid);
            }
        }
        // The versions one end of a row attributes to: the
        // holders of its page entity, or — for an end whose
        // row carries no page id — the version it was filed
        // under, when that version is this unit's own.
        let page_hits = |page_id: &str, filed_version: &str| -> Vec<String> {
            if page_id.is_empty() {
                if unit_versions.iter().any(|v| v == filed_version) {
                    vec![filed_version.to_string()]
                } else {
                    Vec::new()
                }
            } else {
                page_owners.get(page_id).cloned().unwrap_or_default()
            }
        };
        let mut lang_cache: std::collections::HashMap<String, Option<String>> =
            std::collections::HashMap::new();
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for row in &rows {
            if row.kind == "missing" || row.to_slot < 0 {
                continue;
            }
            // Forward contributions first (this unit's
            // versions holding the row's from page); the
            // reverse contributions skip any version the
            // forward end already claimed for this row —
            // the same forward precedence the client's
            // bound_langs_of reads when both ends of a row
            // sit in one version.
            let fwd_nears = page_hits(&row.from_page_id, &row.from_version_id);
            let rev_nears = page_hits(&row.to_page_id, &row.to_version_id);
            let mut contributions: Vec<(&str, &str, bool)> = Vec::new();
            for near in &fwd_nears {
                contributions.push((near.as_str(), row.to_version_id.as_str(), true));
            }
            for near in &rev_nears {
                if !fwd_nears.contains(near) {
                    contributions
                        .push((near.as_str(), row.from_version_id.as_str(), false));
                }
            }
            for (near, far, forward) in contributions {
                let resolve = |cache: &mut std::collections::HashMap<String, Option<String>>,
                               id: &str|
                 -> Option<String> {
                    if let Some(hit) = cache.get(id) {
                        return hit.clone();
                    }
                    // Per-version language model (user ruling
                    // 2026-12-03): a version's language is its
                    // own row's lang; the rendition's birth
                    // language is only the empty-stamp fallback.
                    let lang = self.get_version(id).ok().and_then(|v| {
                        if v.lang.is_empty() {
                            self.get_rendition(&v.rendition_id)
                                .ok()
                                .map(|r| r.lang)
                        } else {
                            Some(v.lang)
                        }
                    });
                    cache.insert(id.to_string(), lang.clone());
                    lang
                };
                let Some(near_lang) = resolve(&mut lang_cache, near) else {
                    continue;
                };
                // Forward (this version is the anchor the
                // binding is filed from): the row's own
                // attribution is the filed language when set
                // — the same rule the client's bound_langs_of
                // reads; the reverse direction keeps the far
                // anchor's own version language. verlabel
                // round 3: a forward stamp naming the anchor
                // version's OWN current language carries no
                // attribution — the batch45 backfill froze
                // stock rows at the target rendition's birth
                // language before per-version marking
                // existed and never re-checked — so it is
                // read as unstamped and the far version's
                // current language is resolved instead. Any
                // other stamp, including a deliberate #105
                // rebind attribution, is read exactly as
                // filed. Such a frozen stamp contributes
                // nothing today (the own-language exclusion
                // below drops it), so this can only add
                // languages to the digest, never remove one.
                let far_resolved = if forward
                    && !row.lang.is_empty()
                    && crate::store::lang_code_of(&row.lang)
                        != crate::store::lang_code_of(&near_lang)
                {
                    Some(row.lang.clone())
                } else {
                    resolve(&mut lang_cache, far)
                };
                let Some(far_lang) = far_resolved else {
                    continue;
                };
                // Code-normalized comparisons, as in the
                // client helper: the attribution is a code,
                // a rendition's lang may be a display name.
                if far_lang.is_empty()
                    || crate::store::lang_code_of(&far_lang)
                        == crate::store::lang_code_of(&near_lang)
                {
                    continue;
                }
                let entry = match out.iter_mut().find(|(id, _)| id == near) {
                    Some(e) => e,
                    None => {
                        out.push((near.to_string(), Vec::new()));
                        out.last_mut().expect("just pushed")
                    }
                };
                if !entry
                    .1
                    .iter()
                    .any(|l| crate::store::lang_code_of(l) == crate::store::lang_code_of(&far_lang))
                {
                    entry.1.push(far_lang);
                }
            }
        }
        Ok(out)
    }

    pub fn delete_page_binding(&self, unit_id: &str, binding_id: &str) -> SResult<()> {
        let n = self
            .conn
            .execute(
                "DELETE FROM page_bindings WHERE id=?1 AND unit_id=?2",
                params![binding_id, unit_id],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("页绑定不存在".into());
        }
        Ok(())
    }

    /// Re-file one binding under another language (the #105
    /// rebind, user ruling 2026-12-02): rewrite ONLY the
    /// row's language attribution. The bound pages, their
    /// slots and the pages' own language marks are untouched
    /// — attribution is the module the binding is filed
    /// under, nothing more. The value is code-normalized the
    /// same way creation defaults are.
    pub fn set_page_binding_lang(
        &self,
        unit_id: &str,
        binding_id: &str,
        lang: &str,
    ) -> SResult<PageBindingRec> {
        let code = crate::store::lang_code_of(lang);
        if code.is_empty() {
            return Err("语言归属不能为空".into());
        }
        let n = self
            .conn
            .execute(
                "UPDATE page_bindings SET lang=?3 WHERE id=?1 AND unit_id=?2",
                params![binding_id, unit_id, code],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("页绑定不存在".into());
        }
        self.list_page_bindings(unit_id)?
            .into_iter()
            .find(|b| b.id == binding_id)
            .ok_or_else(|| "页绑定不存在".into())
    }

    /// One binding row by id, scoped to its owning unit.
    pub fn get_page_binding(
        &self,
        unit_id: &str,
        binding_id: &str,
    ) -> SResult<PageBindingRec> {
        self.list_page_bindings(unit_id)?
            .into_iter()
            .find(|b| b.id == binding_id)
            .ok_or_else(|| "页绑定不存在".to_string())
    }

    /// The binding's effective language group in #105 (user
    /// ruling 2026-12-02): the row's own attribution
    /// (`lang`) when set — grouping reads the
    /// attribution, never the page's mark — and the bound
    /// page's own language (its version's rendition lang)
    /// while the attribution is unset (rows written before
    /// the field existed, or by a path that left it empty).
    /// Empty only when neither resolves.
    pub fn binding_group_lang(&self, b: &PageBindingRec) -> String {
        if !b.lang.is_empty() {
            return b.lang.clone();
        }
        self.get_version(&b.to_version_id)
            .and_then(|v| self.get_rendition(&v.rendition_id))
            .map(|r| r.lang)
            .unwrap_or_default()
    }

    /// Rewrite a binding row's #105 maintenance fields in
    /// place — the re-bind / re-order write (user ruling
    /// 2026-12-02): `lang` moves the row to another
    /// language group （换绑）, `sort` re-orders it inside
    /// its group. The row's identity and its page pairing
    /// never change, and no page's own language mark is
    /// touched — attribution is a property of the binding
    /// alone. A None field is left as it stands.
    pub fn update_page_binding_meta(
        &self,
        unit_id: &str,
        binding_id: &str,
        lang: Option<&str>,
        sort: Option<i64>,
    ) -> SResult<PageBindingRec> {
        let cur = self.get_page_binding(unit_id, binding_id)?;
        let lang = lang.unwrap_or(&cur.lang);
        let sort = sort.unwrap_or(cur.sort);
        self.conn
            .execute(
                "UPDATE page_bindings SET lang=?1, sort=?2 WHERE id=?3 AND unit_id=?4",
                params![lang, sort, binding_id, unit_id],
            )
            .map_err(db_err)?;
        self.get_page_binding(unit_id, binding_id)
    }

    /// Resolve the standing home of a page the library
    /// already holds — the public, semantic-neutral form of
    /// the resolver the import funnel grew (import index
    /// pinning + re-check landing, user rulings 2026-12-03;
    /// generalized for the whole-language switch, user
    /// ruling 2026-12-03): among the PUBLISHED (normal)
    /// versions whose page sequence contains the page
    /// entity — the whole-library walk, in the
    /// `bound_langs_by_version` page-owners style — the
    /// first single-page wrapper version wins (a block
    /// that is just this page is its canonical home);
    /// otherwise the earliest created containing version
    /// (the block the page first landed in, insofar as
    /// creation order tells it: `PageRec` keeps no
    /// provenance, so earliest-created is the standing
    /// approximation). Candidates standing in a deleted or
    /// trashed block, trashed versions themselves, and the
    /// versions in `exclude` (the caller's own fresh
    /// products — for an import open, versions born earlier
    /// in THIS open: a twin slide's fresh wrapper must not
    /// become its own home) never count. Draft / working /
    /// recalled / rejected versions never count either: a
    /// Locked pin resolves to published content, and a pin
    /// naming a recalled version would silently substitute
    /// to a different one — the home must be a version the
    /// pin can hold verbatim. Best-effort: any read failure
    /// resolves to None and the caller keeps its standing
    /// fallback behavior.
    pub fn resolve_page_home(
        &self,
        page_id: &str,
        exclude: &[String],
    ) -> Option<PageHome> {
        let trashed_units = self.trashed_ids("unit").ok()?;
        let trashed_versions = self.trashed_ids("version").ok()?;
        let like = format!("%{page_id}%");
        let rows: Vec<(String, String, i64, String, String, String)> = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT v.id, v.semver, v.page_count, v.pages_json, r.id, r.unit_id \
                     FROM versions v JOIN renditions r ON r.id = v.rendition_id \
                     WHERE v.pages_json LIKE ?1 AND v.status = 'normal' \
                     ORDER BY v.created_ms ASC, v.id ASC",
                )
                .ok()?;
            let mapped = stmt
                .query_map(rusqlite::params![like], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                })
                .ok()?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row.ok()?);
            }
            out
        };
        let mut first: Option<PageHome> = None;
        for (vid, semver, _page_count, pages_json, rid, uid) in rows {
            if exclude.iter().any(|e| e == &vid)
                || trashed_versions.contains(&vid)
                || trashed_units.contains(&uid)
            {
                continue;
            }
            let pages = match serde_json::from_str::<Vec<crate::store::PageInfo>>(&pages_json) {
                Ok(pages) if pages.iter().any(|p| p.id == page_id) => pages,
                _ => continue,
            };
            let home = PageHome {
                unit_id: uid,
                rendition_id: rid,
                version_id: vid,
                semver,
                page_count: pages.len() as i64,
            };
            if pages.len() == 1 {
                return Some(home);
            }
            if first.is_none() {
                first = Some(home);
            }
        }
        first
    }

    /// The page entity one end of a binding row names: the
    /// stored page id, or — for an end whose row carries
    /// none (a row the Store::open alignment could not
    /// resolve) — the page sitting at the row's filed
    /// (version, slot), the deterministic resolution the
    /// alignment pass itself uses. Empty when neither
    /// resolves.
    fn binding_end_page(&self, row: &PageBindingRec, from: bool) -> String {
        let (stored, vid, slot) = if from {
            (&row.from_page_id, &row.from_version_id, row.from_slot)
        } else {
            (&row.to_page_id, &row.to_version_id, row.to_slot)
        };
        if !stored.is_empty() {
            return stored.clone();
        }
        if slot < 0 {
            return String::new();
        }
        self.get_version(vid)
            .ok()
            .and_then(|v| v.pages.get(slot as usize).map(|p| p.id.clone()))
            .unwrap_or_default()
    }

    /// The far language of a binding row read FORWARD (the
    /// anchor page is the row's from end) — the
    /// `bound_langs_by_version` digest's forward rule,
    /// shared verbatim: the row's filed attribution counts
    /// when it names a language other than the anchor
    /// version's own (a deliberate #105 rebind is read
    /// exactly as filed); a stamp naming the anchor's own
    /// language is a frozen backfill value and reads as
    /// unstamped, so the far version's current language
    /// resolves live instead. The reverse read never
    /// consults the stamp: it is the from version's own
    /// effective language (`binding_lang_of`).
    fn binding_far_lang_forward(&self, row: &PageBindingRec) -> String {
        let stamp = crate::store::lang_code_of(&row.lang);
        let anchor = self.binding_lang_of(&row.from_version_id);
        if !stamp.is_empty() && stamp != anchor {
            stamp
        } else {
            self.binding_lang_of(&row.to_version_id)
        }
    }

    /// The counterpart entity one page's binding rows name
    /// for a target language, or None: the per-page scan of
    /// `lang_switch_resolve`'s direct pass, factored out
    /// for the backtrack. The reading rules are the direct
    /// pass's own (missing marks are not bindings; forward
    /// ends read the filed stamp under the
    /// frozen-backfill rule, reverse ends read the from
    /// version's own language; the first matching row in
    /// related order wins). No availability noting happens
    /// here: the available-language union is the direct
    /// pass's business alone, so a language reachable only
    /// through history never enters it (line A2 caliber).
    fn binding_counterpart_for(
        &self,
        rows: &[PageBindingRec],
        pid: &str,
        target: &str,
    ) -> Option<String> {
        if pid.is_empty() || target.is_empty() {
            return None;
        }
        for row in rows.iter() {
            if row.kind == "missing" || row.to_slot < 0 {
                continue;
            }
            let from_pid = self.binding_end_page(row, true);
            let to_pid = self.binding_end_page(row, false);
            let (far_pid, far_lang) = if from_pid == pid {
                (to_pid, self.binding_far_lang_forward(row))
            } else if to_pid == pid {
                (from_pid, self.binding_lang_of(&row.from_version_id))
            } else {
                continue;
            };
            if !far_pid.is_empty() && far_lang == target {
                return Some(far_pid);
            }
        }
        None
    }

    /// Version-history backtrack for one page with no
    /// direct counterpart in the target language (line A2,
    /// user ruling 2026-12-03 14:41): find the nearest
    /// earlier state of the page that WAS bound into the
    /// target language and borrow its counterpart. A
    /// page's earlier states are determined from the
    /// standing records, in this order:
    /// (1) slot succession — the page entity sitting at
    /// this page's slot in an older version of the source
    /// rendition, versions newest-first (created_ms order,
    /// the honest recency axis: semver can be renumbered
    /// by dragging, creation cannot). Only versions OLDER
    /// than the source version are states; trashed
    /// versions do not count (trashed reads as deleted
    /// until restored, the home resolver's caliber), while
    /// draft / working states do (bindings are routinely
    /// made against them in #31).
    /// (2) merge lineage — the page entities merged into
    /// this page (`page_aliases` losers, most recently
    /// merged first), the record `merge_pages` keeps; and
    /// a candidate entity is also read through its own
    /// merge winner (`page_alias_target`), because rows
    /// filed after a merge name the winner while rows
    /// filed before name the loser.
    /// The first state with a binding into the target
    /// language lends its counterpart and the walk stops —
    /// even if that counterpart later proves to have no
    /// published home, the walk never punches through to
    /// an older binding. Returns the counterpart page
    /// entity and the ancestor entity whose binding was
    /// used. Best-effort like the rest of the resolver:
    /// any read failure just narrows the walk.
    fn backtrack_counterpart(
        &self,
        rows: &[PageBindingRec],
        src: &VersionRec,
        pid: &str,
        target: &str,
    ) -> Option<(String, String)> {
        let mut candidates: Vec<String> = Vec::new();
        let mut seen: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        seen.insert(pid.to_string());
        // (1) Slot succession over the source rendition's
        // older versions, newest first.
        if let Some(slot) = src.pages.iter().position(|p| &p.id == pid) {
            let trashed = self.trashed_ids("version").unwrap_or_default();
            let history: Vec<(String, String)> = {
                let mut out = Vec::new();
                if let Ok(mut stmt) = self.conn.prepare(
                    "SELECT id, pages_json FROM versions \
                     WHERE rendition_id=?1 \
                     ORDER BY created_ms DESC, id DESC",
                ) {
                    if let Ok(mapped) = stmt.query_map(
                        rusqlite::params![src.rendition_id],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                            ))
                        },
                    ) {
                        for row in mapped {
                            if let Ok(pair) = row {
                                out.push(pair);
                            }
                        }
                    }
                }
                out
            };
            let mut past_src = false;
            for (vid, pages_json) in &history {
                if vid == &src.id {
                    past_src = true;
                    continue;
                }
                if !past_src || trashed.contains(vid) {
                    continue;
                }
                let pages = match serde_json::from_str::<
                    Vec<crate::store::PageInfo>,
                >(pages_json)
                {
                    Ok(pages) => pages,
                    Err(_) => continue,
                };
                if let Some(info) = pages.get(slot) {
                    if seen.insert(info.id.clone()) {
                        candidates.push(info.id.clone());
                    }
                }
            }
        }
        // (2) Merge predecessors of this page.
        {
            let mut losers: Vec<String> = Vec::new();
            if let Ok(mut stmt) = self.conn.prepare(
                "SELECT loser_id FROM page_aliases \
                 WHERE winner_id=?1 \
                 ORDER BY created_ms DESC, loser_id ASC",
            ) {
                if let Ok(mapped) = stmt.query_map(
                    rusqlite::params![pid],
                    |row| row.get::<_, String>(0),
                ) {
                    for row in mapped {
                        if let Ok(loser) = row {
                            losers.push(loser);
                        }
                    }
                }
            }
            for loser in losers {
                if seen.insert(loser.clone()) {
                    candidates.push(loser);
                }
            }
        }
        for cand in &candidates {
            if let Some(q) =
                self.binding_counterpart_for(rows, cand, target)
            {
                return Some((q, cand.clone()));
            }
            if let Ok(Some(winner)) = self.page_alias_target(cand) {
                if winner != *cand && !winner.is_empty() {
                    if let Some(q) =
                        self.binding_counterpart_for(rows, &winner, target)
                    {
                        return Some((q, cand.clone()));
                    }
                }
            }
        }
        None
    }

    /// Whole-index / whole-showroom language switching
    /// (langswitch line A, user ruling 2026-12-03): resolve
    /// a batch of entry page sets against one target
    /// language, through the page bindings — NEVER by
    /// guessing a rendition's language (the retired
    /// `derive_english_index` caliber, explicitly cut off
    /// here). Each item names the version its entry
    /// currently resolves or is pinned to, plus the
    /// entry's page entity ids when it excerpts a subset.
    /// Per page, the counterpart for the target language
    /// is read off the source unit's RELATED binding rows
    /// (both directions, page-entity attribution — the
    /// digest's caliber, so same-unit and cross-unit
    /// bindings both count, the case #105's single-page
    /// swap cannot reach); the first matching row in
    /// related order (binding creation order) wins. The
    /// counterpart page then lands on its standing home
    /// (`resolve_page_home`: published versions only, so a
    /// counterpart that lives only in a historical version
    /// pins THAT version, never the block's latest). A page
    /// with NO direct counterpart falls to the
    /// version-history backtrack (`backtrack_counterpart`,
    /// line A2): the nearest earlier state of the same
    /// slot / page lineage that WAS bound into the target
    /// language lends its counterpart, and the pair says
    /// so (`backtracked` / `via_page_id`); a page carrying
    /// an explicit missing mark for the target language
    /// never backtracks — the mark is the standing
    /// declaration about that page, newer than any history.
    /// An entry switches whole or not at all — its switched
    /// form is one Locked entry on the shared home
    /// version — and a page with no counterpart, or whose
    /// counterpart has no published home, keeps the whole
    /// entry in its own language and is named in
    /// `missing_pages`; no item ever fails the batch.
    /// Best-effort throughout, like the home resolver: a
    /// read failure degrades the affected page or item,
    /// never the call. See `LangSwitchEntryResult` for the
    /// state vocabulary the client faces consume.
    pub fn lang_switch_resolve(
        &self,
        items: &[LangSwitchItem],
        target_lang: &str,
    ) -> LangSwitchOutcome {
        let target = crate::store::lang_code_of(target_lang);
        let mut available: Vec<String> = Vec::new();
        let mut results: Vec<LangSwitchEntryResult> = Vec::new();
        let mut rows_cache: std::collections::HashMap<String, Vec<PageBindingRec>> =
            std::collections::HashMap::new();
        let mut home_cache: std::collections::HashMap<String, Option<PageHome>> =
            std::collections::HashMap::new();
        for item in items {
            let src = match self.get_version(&item.version_id) {
                Ok(v) => v,
                Err(_) => {
                    results.push(LangSwitchEntryResult {
                        state: "unavailable".into(),
                        entry: None,
                        home: None,
                        pairs: Vec::new(),
                        missing_pages: Vec::new(),
                        scattered: false,
                    });
                    continue;
                }
            };
            let src_unit = self
                .get_rendition(&src.rendition_id)
                .map(|r| r.unit_id)
                .unwrap_or_default();
            let own_lang = self.binding_lang_of(&src.id);
            note_available(&mut available, &own_lang);
            let page_ids: Vec<String> = item
                .pages
                .clone()
                .unwrap_or_else(|| src.pages.iter().map(|p| p.id.clone()).collect())
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect();
            if target.is_empty() || target == own_lang {
                // Kept: the entry already stands in the
                // target language (or no target was named —
                // the harvest-only probe the faces use to
                // learn `available_langs`). Pairs are the
                // identity mapping onto the source version.
                let pairs = page_ids
                    .iter()
                    .map(|pid| LangSwitchPair {
                        from_page_id: pid.clone(),
                        to_page_id: pid.clone(),
                        to_slot: src
                            .pages
                            .iter()
                            .position(|p| &p.id == pid)
                            .map(|n| n as i64)
                            .unwrap_or(-1),
                        marked_missing: false,
                        backtracked: false,
                        via_page_id: String::new(),
                    })
                    .collect();
                results.push(LangSwitchEntryResult {
                    state: "kept".into(),
                    entry: None,
                    home: Some(PageHome {
                        unit_id: src_unit,
                        rendition_id: src.rendition_id.clone(),
                        version_id: src.id.clone(),
                        semver: src.semver.clone(),
                        page_count: src.page_count,
                    }),
                    pairs,
                    missing_pages: Vec::new(),
                    scattered: false,
                });
                continue;
            }
            if page_ids.is_empty() {
                results.push(LangSwitchEntryResult {
                    state: "missing".into(),
                    entry: None,
                    home: None,
                    pairs: Vec::new(),
                    missing_pages: Vec::new(),
                    scattered: false,
                });
                continue;
            }
            let rows = rows_cache.entry(src_unit.clone()).or_insert_with(|| {
                self.list_related_page_bindings(&src_unit).unwrap_or_default()
            });
            // Per page: the counterpart entity the bindings
            // name for the target language (first matching
            // row wins), every bound language noted for the
            // union, and the explicit missing marks. A page
            // with no direct counterpart and no missing mark
            // falls to the version-history backtrack, which
            // notes the ancestor entity it borrowed from in
            // `vias` (aligned with the other vectors).
            let mut counterparts: Vec<Option<String>> = Vec::new();
            let mut marks: Vec<bool> = Vec::new();
            let mut vias: Vec<Option<String>> = Vec::new();
            for pid in &page_ids {
                let mut counterpart: Option<String> = None;
                let mut marked_missing = false;
                for row in rows.iter() {
                    if row.kind == "missing" || row.to_slot < 0 {
                        if self.binding_end_page(row, true) == *pid
                            && crate::store::lang_code_of(
                                &self.binding_group_lang(row),
                            ) == target
                        {
                            marked_missing = true;
                        }
                        continue;
                    }
                    let from_pid = self.binding_end_page(row, true);
                    let to_pid = self.binding_end_page(row, false);
                    let (far_pid, far_lang) = if from_pid == *pid {
                        (to_pid, self.binding_far_lang_forward(row))
                    } else if to_pid == *pid {
                        (from_pid, self.binding_lang_of(&row.from_version_id))
                    } else {
                        continue;
                    };
                    if far_pid.is_empty() {
                        continue;
                    }
                    note_available(&mut available, &far_lang);
                    if far_lang == target && counterpart.is_none() {
                        counterpart = Some(far_pid);
                    }
                }
                let mut via: Option<String> = None;
                if counterpart.is_none() && !marked_missing {
                    if let Some((q, ancestor)) =
                        self.backtrack_counterpart(rows, &src, pid, &target)
                    {
                        counterpart = Some(q);
                        via = Some(ancestor);
                    }
                }
                counterparts.push(counterpart);
                marks.push(marked_missing);
                vias.push(via);
            }
            // Land each counterpart on its standing home,
            // aligned with the counterparts vector.
            let mut homes: Vec<Option<PageHome>> = Vec::new();
            for q in &counterparts {
                let h = match q {
                    Some(q) => home_cache
                        .entry(q.clone())
                        .or_insert_with(|| self.resolve_page_home(q, &[]))
                        .clone(),
                    None => None,
                };
                homes.push(h);
            }
            let mut missing_pages: Vec<String> = Vec::new();
            let mut pairs: Vec<LangSwitchPair> = Vec::new();
            for (i, pid) in page_ids.iter().enumerate() {
                let usable = counterparts[i].is_some() && homes[i].is_some();
                if !usable {
                    missing_pages.push(pid.clone());
                }
                let (to_pid, to_slot) = match (&counterparts[i], &homes[i]) {
                    (Some(q), Some(h)) => {
                        let slot = self
                            .get_version(&h.version_id)
                            .ok()
                            .and_then(|v| {
                                v.pages.iter().position(|p| &p.id == q)
                            })
                            .map(|n| n as i64)
                            .unwrap_or(-1);
                        (q.clone(), slot)
                    }
                    (Some(q), None) => (q.clone(), -1),
                    _ => (String::new(), -1),
                };
                pairs.push(LangSwitchPair {
                    from_page_id: pid.clone(),
                    to_page_id: to_pid,
                    to_slot,
                    marked_missing: marks[i],
                    backtracked: vias[i].is_some(),
                    via_page_id: vias[i].clone().unwrap_or_default(),
                });
            }
            if !missing_pages.is_empty() {
                results.push(LangSwitchEntryResult {
                    state: "missing".into(),
                    entry: None,
                    home: None,
                    pairs,
                    missing_pages,
                    scattered: false,
                });
                continue;
            }
            // Every page has a counterpart with a published
            // home: the entry switches only when they all
            // cohabit the first page's home version.
            let cand = homes[0].clone().unwrap_or(PageHome {
                unit_id: String::new(),
                rendition_id: String::new(),
                version_id: String::new(),
                semver: String::new(),
                page_count: 0,
            });
            let cand_pages: Vec<String> = self
                .get_version(&cand.version_id)
                .map(|v| v.pages.iter().map(|p| p.id.clone()).collect())
                .unwrap_or_default();
            let cohabit = !cand.version_id.is_empty()
                && counterparts.iter().all(|q| {
                    q.as_ref()
                        .is_some_and(|q| cand_pages.iter().any(|p| p == q))
                });
            if !cohabit {
                results.push(LangSwitchEntryResult {
                    state: "missing".into(),
                    entry: None,
                    home: None,
                    pairs,
                    missing_pages: Vec::new(),
                    scattered: true,
                });
                continue;
            }
            for pair in pairs.iter_mut() {
                if !pair.to_page_id.is_empty() {
                    pair.to_slot = cand_pages
                        .iter()
                        .position(|p| p == &pair.to_page_id)
                        .map(|n| n as i64)
                        .unwrap_or(-1);
                }
            }
            let entry = crate::model::IndexEntry {
                unit_id: crate::model::Id(cand.unit_id.clone()),
                rendition_id: crate::model::Id(cand.rendition_id.clone()),
                lang: target.clone(),
                policy: crate::model::EntryPolicy::Locked {
                    version_id: crate::model::Id(cand.version_id.clone()),
                },
                locked_semver: Some(cand.semver.clone()),
                excerpt_slots: Some(
                    counterparts.iter().filter_map(|q| q.clone()).collect(),
                ),
            };
            results.push(LangSwitchEntryResult {
                state: "bound".into(),
                entry: Some(entry),
                home: Some(cand),
                pairs,
                missing_pages: Vec::new(),
                scattered: false,
            });
        }
        LangSwitchOutcome {
            lang: target,
            entries: results,
            available_langs: available,
        }
    }

    // ---------- search ----------

    /// Full-text-ish search over extracted slide text and titles; only units
    /// in visible groups are returned (invisible content must not leak).
    pub fn search(
        &self,
        q: &str,
        visible: Option<&HashSet<String>>,
    ) -> SResult<Vec<(UnitRec, VersionRec)>> {
        let like = format!("%{q}%");
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {} FROM versions WHERE text_all LIKE ?1 OR pages_json LIKE ?1 ORDER BY created_ms DESC LIMIT 100",
                Self::VERSION_COLS
            ))
            .map_err(db_err)?;
        let versions = stmt
            .query_map(params![like], Self::row_to_version)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let mut out = Vec::new();
        for v in versions {
            let rend = self.get_rendition(&v.rendition_id)?;
            let unit = self.get_unit(&rend.unit_id)?;
            if let Some(set) = visible {
                if !set.contains(&unit.group_id) {
                    continue;
                }
            }
            out.push((unit, v));
        }
        Ok(out)
    }
}

/// Note a language in a switch outcome's available set
/// (discovery order, each language once; the empty code
/// never counts).
fn note_available(available: &mut Vec<String>, code: &str) {
    if !code.is_empty() && !available.iter().any(|c| c == code) {
        available.push(code.to_string());
    }
}

/// The result of `Store::move_pages_to_language`: the target
/// rendition line and the working draft that now holds the
/// pages, whether the source kept its pages (a copy off a
/// published version) or gave them up (a move off a draft /
/// working version), and how many pages landed.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LangMoveOutcome {
    pub rendition_id: String,
    pub version_id: String,
    pub copied: bool,
    pub moved: usize,
}

/// The result of `Store::move_version_pages` (deferred cut,
/// stage 1): how many pages moved, and the two version rows
/// between which they moved (the same id twice for a
/// within-version move). The client registers its undo and
/// its summary off this report.
#[derive(Debug, Clone, serde::Serialize)]
pub struct MoveReport {
    pub moved: usize,
    pub src_version: String,
    pub dst_version: String,
}
