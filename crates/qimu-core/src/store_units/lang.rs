use super::*;

impl Store {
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

    /// The CONTENT-LANGUAGE PREFERENCE (language spec
    /// 2026-12-06 §二.2, line L1): the ONE global statement
    /// of which language the user wants content presented
    /// in. It is a single-value setting of its own
    /// (`content_language`, one code). Before line L1 the
    /// preference was DEFINED as the content list's head,
    /// so a toolbar pick had to reorder the whole list
    /// (the "promotion" the spec forbids: the list's order
    /// also feeds the old model's presentation derivations,
    /// so one pick silently re-ranked them all). The stored
    /// preference, verbatim: None when no pick was ever
    /// written to this library.
    pub fn content_language_preference(&self) -> Option<String> {
        let raw = self.get_setting("content_language").ok().flatten()?;
        let code = crate::store::lang_code_of(raw.trim());
        if code.is_empty() {
            None
        } else {
            Some(code)
        }
    }

    /// The effective content-language preference: the
    /// stored preference when one stands; before the first
    /// write, the content list's head — the very value the
    /// preference was defined to be before it became its
    /// own setting, so an upgraded library presents exactly
    /// what it presented before. An initial value, not a
    /// live binding: a later list reorder does NOT move an
    /// already-written preference, and the read never
    /// writes anything back.
    pub fn content_language(&self) -> String {
        if let Some(code) = self.content_language_preference() {
            return code;
        }
        self.configured_lang_codes()
            .into_iter()
            .next()
            .unwrap_or_default()
    }

    /// Write the content-language preference (the toolbar
    /// Swap pick and the settings card's 设为偏好 land
    /// here, through the settings content-language route).
    /// The write touches the `content_language` setting
    /// ONLY — never the content list's order, never the
    /// base-language table: the three language systems
    /// stay independent (spec §二). The code is normalized
    /// with the shared table; an empty code is refused. A
    /// code outside the content list is stored as picked:
    /// the preference is the user's statement and stands
    /// even if the list later loses the language
    /// (resolution falls back per version; the pick itself
    /// is never rewritten by a fallback).
    pub fn set_content_language(&self, code: &str) -> SResult<String> {
        let code = crate::store::lang_code_of(code.trim());
        if code.is_empty() {
            return Err("内容语言偏好不能为空".into());
        }
        self.set_setting("content_language", &code)?;
        Ok(code)
    }

    /// The stored base-language order, verbatim (codes):
    /// the `base_languages` setting, a JSON list written
    /// only by `set_base_lang_order` / `sync_base_languages`.
    /// None when the setting was never written (a library
    /// predating the base table) or does not parse.
    fn stored_base_lang_order(&self) -> Option<Vec<String>> {
        let raw = self.get_setting("base_languages").ok().flatten()?;
        let parsed: Vec<String> = serde_json::from_str(&raw).ok()?;
        let mut out: Vec<String> = Vec::new();
        for c in &parsed {
            let code = crate::store::lang_code_of(c);
            if !code.is_empty() && !out.contains(&code) {
                out.push(code);
            }
        }
        Some(out)
    }

    /// The BASE-LANGUAGE order (基准语言独立排序， user
    /// ruling 2026-12-05 01:37): a ranking SEPARATE from
    /// the content-language priority (`configured_lang_codes`),
    /// stored under its own setting, untouched by the
    /// toolbar preference pick and by content-list reorders.
    /// It governs ONE
    /// thing: which member of an entry's explicit binding
    /// set is the set's base version — the fallback an
    /// entry presents (with the missing-translation mark)
    /// when the set holds no member in the presentation
    /// language. It never feeds the in-use three-key
    /// derivation. The read is self-completing: the stored
    /// order first, then any configured content language
    /// the stored table does not name yet, in the content
    /// list's own standing order — so a language that
    /// entered the content list through any door reads as
    /// the table's last rank even before a sync persists
    /// it there. The completion is a read-side convenience
    /// only and writes nothing; and the order it completes
    /// from is the list's standing order, NOT the
    /// content-language preference — since line L1 the
    /// preference is a separate single-value setting
    /// (`content_language`) that this read never consults,
    /// and no preference write ever reorders the content
    /// list or this table.
    pub fn base_lang_order(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if let Some(stored) = self.stored_base_lang_order() {
            for c in stored {
                if !out.contains(&c) {
                    out.push(c);
                }
            }
        }
        for c in self.configured_lang_codes() {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    }

    /// Store the base-language order (the settings card's
    /// drag save): codes only, deduplicated, in the given
    /// order. The list is the ranking and nothing else —
    /// membership in the content list is neither required
    /// nor checked here (a language removed from the
    /// content list keeps its rank harmlessly; the read
    /// side only ever ranks set members, which are real
    /// versions' languages).
    pub fn set_base_lang_order(&self, codes: &[String]) -> SResult<()> {
        let mut clean: Vec<String> = Vec::new();
        for c in codes {
            let code = crate::store::lang_code_of(c);
            if !code.is_empty() && !clean.contains(&code) {
                clean.push(code);
            }
        }
        self.set_setting(
            "base_languages",
            &serde_json::to_string(&clean).unwrap_or_default(),
        )
    }

    /// Bring the stored base table up to date with the
    /// content-language list (新语言自动入表， user ruling
    /// 2026-12-05 01:37): every configured language the
    /// stored table lacks is appended at its END — the
    /// lowest base rank, never disturbing the order the
    /// user arranged — and the appended codes are returned
    /// so the caller can raise the one merged notice. A
    /// library with no stored table yet gets its initial
    /// table generated from the content list's standing
    /// order (the ruling's initial value) and reports NOTHING
    /// appended: the initial build is not a round of new
    /// languages. Idempotent.
    pub fn sync_base_languages(&self) -> SResult<Vec<String>> {
        let merged = self.base_lang_order();
        match self.stored_base_lang_order() {
            None => {
                self.set_base_lang_order(&merged)?;
                Ok(Vec::new())
            }
            Some(stored) => {
                let appended: Vec<String> = merged
                    .iter()
                    .filter(|c| !stored.contains(c))
                    .cloned()
                    .collect();
                if merged != stored {
                    self.set_base_lang_order(&merged)?;
                }
                Ok(appended)
            }
        }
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
    /// failure after the source removal rolls the removal back
    /// with it (the manual re-insert compensation remains as
    /// the second line of defence for a caller-held
    /// transaction).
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
        // invariants), then lands them in the target. The whole
        // segment runs under one transaction guard (the
        // store-wide pattern), so a failure — or a crash —
        // after the removal rolls the removal back with it:
        // pages can no longer be stranded between lines. The
        // manual re-insert compensation below remains as the
        // second line of defence for the joined case (a caller
        // already holds the transaction, so there is no
        // transaction of our own to roll back).
        let tx = if self.conn.is_autocommit() {
            Some(self.conn.unchecked_transaction().map_err(db_err)?)
        } else {
            None
        };
        let mut removed = false;
        let landed = (|| -> SResult<(String, VersionRec)> {
            if moving {
                self.remove_draft_pages(&src.id, &moved_ids)?;
                removed = true;
            }
            match (&existing, &existing_surface) {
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
            }
        })();
        match landed {
            Ok((rendition_id, v)) => {
                if let Some(tx) = tx {
                    tx.commit().map_err(db_err)?;
                }
                Ok(LangMoveOutcome {
                    rendition_id,
                    version_id: v.id.clone(),
                    copied: !moving,
                    moved: moved_pages.len(),
                })
            }
            Err(e) => {
                // With our own transaction the rollback has
                // already restored the pages — compensating
                // would insert them a second time. Compensate
                // only in the joined case, and only when the
                // removal actually happened (a failed removal
                // never reaches the landing, exactly as
                // before).
                if tx.is_none() && removed {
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
}

#[cfg(test)]
mod base_lang_order_tests {
    use super::*;

    fn temp_store(tag: &str) -> (Store, std::path::PathBuf) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-base-lang-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        (store, root)
    }

    /// The settings base-language card's write must land in
    /// the very setting the resolver reads: the
    /// `base_languages` key holding a JSON list of codes,
    /// and `base_lang_order` must hand the written order
    /// back untouched (line P acceptance: write an order,
    /// read the same order back).
    #[test]
    fn base_lang_order_round_trips_through_the_setting() {
        let (store, root) = temp_store("roundtrip");
        let want: Vec<String> = vec!["en".into(), "zh".into(), "ja".into()];
        store.set_base_lang_order(&want).unwrap();
        let raw = store
            .get_setting("base_languages")
            .unwrap()
            .expect("the write landed in the base_languages setting");
        assert_eq!(raw, "[\"en\",\"zh\",\"ja\"]");
        assert_eq!(store.base_lang_order(), want);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A write normalizes display names to codes and
    /// deduplicates; the read side then completes the
    /// order with configured languages the table does not
    /// name (the default content list's ja here) — the
    /// stored value itself stays exactly what was written.
    #[test]
    fn base_lang_order_write_normalizes_and_read_completes() {
        let (store, root) = temp_store("normalize");
        store
            .set_base_lang_order(&["\u{82f1}\u{8bed}".into(), "en".into(), "zh".into()])
            .unwrap();
        let raw = store
            .get_setting("base_languages")
            .unwrap()
            .expect("the write landed in the base_languages setting");
        assert_eq!(raw, "[\"en\",\"zh\"]");
        assert_eq!(store.base_lang_order(), vec!["en", "zh", "ja"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Line L1: before any pick is written, the effective
    /// preference is the content list's head (the value the
    /// preference was defined to be) and the stored
    /// preference is absent.
    #[test]
    fn content_language_defaults_to_the_list_head() {
        let (store, root) = temp_store("pref-default");
        assert_eq!(store.content_language_preference(), None);
        assert_eq!(store.content_language(), "zh");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Line L1 initialization: a library whose content
    /// list was reordered under the old definition (its
    /// head is 英语） presents that head as its preference
    /// until a pick is written to the new key — the
    /// upgrade does not change what anyone sees.
    #[test]
    fn content_language_initializes_from_an_existing_list_head() {
        let (store, root) = temp_store("pref-init");
        store
            .set_setting("languages", "[\"英语\",\"中文\",\"日语\"]")
            .unwrap();
        assert_eq!(store.content_language_preference(), None);
        assert_eq!(store.content_language(), "en");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The preference write lands in its own setting ONLY:
    /// after it, the content list and the base table are
    /// byte-for-byte what they were. This is the promotion
    /// regression test — a toolbar pick used to rewrite
    /// the whole list order.
    #[test]
    fn content_language_write_touches_neither_list_nor_base_table() {
        let (store, root) = temp_store("pref-write");
        let list_before = store.get_setting("languages").unwrap();
        let base_before = store.get_setting("base_languages").unwrap();
        let stored = store.set_content_language("英语").unwrap();
        assert_eq!(stored, "en");
        assert_eq!(
            store.get_setting("content_language").unwrap(),
            Some("en".to_string())
        );
        assert_eq!(
            store.content_language_preference(),
            Some("en".to_string())
        );
        assert_eq!(store.content_language(), "en");
        assert_eq!(store.get_setting("languages").unwrap(), list_before);
        assert_eq!(store.get_setting("base_languages").unwrap(), base_before);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An empty pick is refused and leaves no trace; and
    /// the base order's read completion follows the content
    /// list's standing order and does NOT move when the
    /// preference is written (the G-03 decoupling, pinned).
    #[test]
    fn content_language_rejects_empty_and_base_tail_ignores_the_preference() {
        let (store, root) = temp_store("pref-g03");
        assert!(store.set_content_language("").is_err());
        assert_eq!(store.content_language_preference(), None);
        store
            .set_setting("languages", "[\"英语\",\"中文\",\"日语\"]")
            .unwrap();
        store.set_base_lang_order(&["zh".into()]).unwrap();
        assert_eq!(store.base_lang_order(), vec!["zh", "en", "ja"]);
        store.set_content_language("ja").unwrap();
        assert_eq!(store.base_lang_order(), vec!["zh", "en", "ja"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
