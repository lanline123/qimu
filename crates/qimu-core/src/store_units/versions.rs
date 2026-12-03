use super::*;

impl Store {
    pub(super) fn row_to_version(r: &rusqlite::Row) -> rusqlite::Result<VersionRec> {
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

    pub(super) const VERSION_COLS: &'static str = "id, rendition_id, semver, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, scripts_json, line_pos, pub_reason, pub_by, pub_at, lang";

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
}
