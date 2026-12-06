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

