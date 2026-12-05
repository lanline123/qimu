use super::*;

impl Store {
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
    /// Rows are the digest's ONLY source (user ruling
    /// 2026-12-05, retiring the 2026-12-03 16:45 sibling
    /// lines): the block-level sibling pass that used to
    /// name the languages of the unit's other standing
    /// versions is gone — a version's entry names exactly
    /// the languages its real binding rows reach, so a
    /// version with no rows has no entry at all. The
    /// client's mirror read (bound_langs_of's version
    /// face) applies the same rows-only rule, so both
    /// surfaces keep naming the same sets.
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
                .prepare("SELECT v.id FROM versions v JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id=?1 ORDER BY v.created_ms ASC, v.id ASC")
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
        // One version's language, cached — the read the
        // row pass below resolves through.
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

    /// Delete one page-binding row — the #105 unbind write,
    /// and the only live unbind entry in core: destruction
    /// cascades (delete_version, unit purge) delete rows
    /// together with their versions and never come through
    /// here, and undo replays its own SQL, so the renumber
    /// below can never fire inside a restore.
    ///
    /// Unbind renumber (user model 2026-12-05 13:31; scope
    /// ruling 13:46 — new unbinds only, no stock migration):
    /// numbers are unique per module and a shared number
    /// means a binding set, so when this deletion makes a
    /// version LEAVE the set it belonged to while another
    /// member of that set still holds its number, the
    /// departed version takes a fresh module-unique number
    /// and the set keeps the old one. Departure is judged
    /// per endpoint of the deleted row, counterpart (to)
    /// side first: when a set splits in two, the side judged
    /// first renumbers and the other side then finds its
    /// number unshared and keeps it — exactly one new number
    /// is minted. "Leaves the set" is judged on the whole
    /// version: it must share no page binding with any
    /// former set member once this row is gone, so a
    /// per-page unbind renumbers only when the version's
    /// LAST shared row is deleted; a version whose number
    /// no former member still holds keeps it. Missing-
    /// translation marks never link a set and never trigger
    /// any of this. Entry pointers name version rows by id
    /// and never move — only the departed row's number
    /// changes, with a renumber-ledger record.
    pub fn delete_page_binding(&self, unit_id: &str, binding_id: &str) -> SResult<()> {
        // The delete and a possible renumber land together
        // or not at all (the delete_version transaction
        // guard pattern): join an ambient transaction when
        // there is one, own one otherwise.
        let tx = if self.conn.is_autocommit() {
            Some(self.conn.unchecked_transaction().map_err(db_err)?)
        } else {
            None
        };
        let outcome = self.delete_page_binding_inner(unit_id, binding_id);
        match (outcome, tx) {
            (Ok(()), Some(tx)) => {
                tx.commit().map_err(db_err)?;
                Ok(())
            }
            (Ok(()), None) => Ok(()),
            (Err(e), _) => Err(e),
        }
    }

    fn delete_page_binding_inner(&self, unit_id: &str, binding_id: &str) -> SResult<()> {
        let row = self
            .list_page_bindings(unit_id)?
            .into_iter()
            .find(|b| b.id == binding_id)
            .ok_or_else(|| "页绑定不存在".to_string())?;
        // The endpoints' binding sets, captured BEFORE the
        // delete — after it, the departed side's former set
        // is no longer computable from the anchor.
        let links_set = row.kind != "missing" && row.to_slot >= 0;
        let mut endpoints: Vec<String> = Vec::new();
        if links_set {
            for vid in [&row.to_version_id, &row.from_version_id] {
                if !endpoints.contains(vid) {
                    endpoints.push(vid.clone());
                }
            }
        }
        let former: Vec<Vec<VersionRec>> = endpoints
            .iter()
            .map(|vid| self.bound_version_set(vid))
            .collect();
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
        for (vid, former_set) in endpoints.iter().zip(former.iter()) {
            self.renumber_departed_after_unbind(vid, former_set)?;
        }
        Ok(())
    }

    /// The unbind renumber of ONE endpoint version (see
    /// `delete_page_binding`): if the version has left its
    /// former binding set and a former member still holds
    /// its number, mint it a fresh module-unique number in
    /// its own unit. Anything else — still a set member,
    /// unnumbered, or the number already unshared — keeps
    /// the number it has.
    fn renumber_departed_after_unbind(
        &self,
        version_id: &str,
        former_set: &[VersionRec],
    ) -> SResult<()> {
        let cur = match self.get_version(version_id) {
            Ok(v) => v,
            Err(_) => return Ok(()),
        };
        if cur.semver.is_empty() {
            return Ok(());
        }
        let now_set = self.bound_version_set(version_id);
        let still_member = now_set.iter().any(|m| {
            m.id != version_id && former_set.iter().any(|f| f.id == m.id)
        });
        if still_member {
            return Ok(());
        }
        // Live re-read of the former members' numbers: in a
        // two-way split the side judged first has already
        // taken its new number by the time the second side
        // is judged, so the second side finds its number
        // unshared and keeps it.
        let still_held = former_set
            .iter()
            .filter(|f| f.id != version_id)
            .any(|f| {
                self.get_version(&f.id)
                    .map(|v| v.semver == cur.semver)
                    .unwrap_or(false)
            });
        if !still_held {
            return Ok(());
        }
        let cand = self.next_unit_number(
            &cur.rendition_id,
            crate::semver::Increment::Minor,
            Some(version_id),
        )?;
        self.conn
            .execute(
                "UPDATE versions SET semver=?2, major=?3, minor=?4, patch=?5 WHERE id=?1",
                params![
                    version_id,
                    cand.to_string(),
                    semver_part(cand.major),
                    semver_part(cand.minor),
                    semver_part(cand.patch)
                ],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT INTO version_renumbers(id, version_id, from_semver, to_semver, reason, by, at_ms) VALUES(?1,?2,?3,?4,?5,'',?6)",
                params![
                    new_id("rnm"),
                    version_id,
                    cur.semver,
                    cand.to_string(),
                    "解绑后脱离绑定集，改占模块内新号",
                    now_ms()
                ],
            )
            .map_err(db_err)?;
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

    /// The versions of one unit as the block-level
    /// language derivations read them (block-pair line,
    /// user ruling 2026-12-03 16:45): every standing
    /// version — the trash overlay excluded, trashed
    /// reads as deleted — paired with its effective
    /// language code (`binding_lang_of`), newest number
    /// first (major / minor / patch / created_ms, the
    /// version wall's own axis). Best-effort like the
    /// rest of the resolver: a read failure yields an
    /// empty list and the derivations riding on it
    /// simply find nothing.
    fn block_versions(&self, unit_id: &str) -> Vec<(VersionRec, String)> {
        if unit_id.is_empty() {
            return Vec::new();
        }
        let trashed = self.trashed_ids("version").unwrap_or_default();
        let ids: Vec<String> = {
            let mut out = Vec::new();
            if let Ok(mut stmt) = self.conn.prepare(
                "SELECT v.id FROM versions v \
                 JOIN renditions r ON r.id = v.rendition_id \
                 WHERE r.unit_id=?1 \
                 ORDER BY v.major DESC, v.minor DESC, v.patch DESC, \
                 v.created_ms DESC, v.id DESC",
            ) {
                if let Ok(mapped) =
                    stmt.query_map(params![unit_id], |row| {
                        row.get::<_, String>(0)
                    })
                {
                    for row in mapped {
                        if let Ok(id) = row {
                            out.push(id);
                        }
                    }
                }
            }
            out
        };
        let mut out = Vec::new();
        for id in ids {
            if trashed.contains(&id) {
                continue;
            }
            if let Ok(v) = self.get_version(&id) {
                let lang = self.binding_lang_of(&id);
                out.push((v, lang));
            }
        }
        out
    }

    /// The counterpart evidence that vetoes the Kept
    /// shortcut in `lang_switch_resolve` (user ruling
    /// 2026-12-03): the fed version's effective language
    /// already equals the target, so the switch would
    /// keep the entry as-is without ever consulting the
    /// bindings — but the version's stamp can disagree
    /// with its pages' content (a version born in a
    /// target-language rendition holding source-language
    /// pages wears the target stamp), and a counterpart
    /// the user actually made must not be silenced by
    /// that disagreement. Existence-only, over the
    /// entry's own pages; any one page suffices:
    /// (1) a direct binding row naming a DIFFERENT page
    /// entity for the target language, read by the
    /// resolver's own rules (`binding_counterpart_for` —
    /// missing marks never count);
    /// (2) a version-history state of the page that was
    /// bound into the target language (the A2 walk,
    /// `backtrack_counterpart`), again landing on a
    /// different entity.
    /// A third layer — a block-level positional
    /// counterpart — stood here until the 2026-12-05
    /// 01:37 ruling: entry resolution reads explicit
    /// bindings only, so a same-block version is not
    /// evidence. A page is never its own counterpart:
    /// identity pairings are not evidence under any layer.
    fn has_counterpart_evidence(
        &self,
        rows: &[PageBindingRec],
        src: &VersionRec,
        page_ids: &[String],
        target: &str,
    ) -> bool {
        if target.is_empty() {
            return false;
        }
        for pid in page_ids {
            if let Some(q) = self.binding_counterpart_for(rows, pid, target) {
                if q != *pid {
                    return true;
                }
            }
            if let Some((q, _)) =
                self.backtrack_counterpart(rows, src, pid, target)
            {
                if q != *pid {
                    return true;
                }
            }
            // The block-positional layer that used to
            // stand here is gone (user ruling 2026-12-05
            // 01:37): a same-block version in the target
            // language is not counterpart evidence for an
            // entry — only bindings are.
        }
        false
    }

    /// The explicit binding set of one version (解绑模型，
    /// user ruling 2026-12-05 01:37): the connected
    /// component of the version-level binding graph — two
    /// versions are members of one set when a chain of
    /// page-binding rows links them (missing-translation
    /// marks are not bindings and never link). Binding and
    /// unbinding change NOTHING but this membership: an
    /// entry's version pointer never moves, and after an
    /// unbind splits a set, every entry stays by identity
    /// on the side of the version it references. (The one
    /// write an unbind adds beyond membership is a NUMBER:
    /// a version that leaves its set while a former member
    /// still holds its number takes a fresh module-unique
    /// number — see `delete_page_binding`. Pointers name
    /// rows, never numbers, so entries are untouched by
    /// it.) Entry
    /// resolution reads THIS set and nothing else — the
    /// block-level positional derivation is not a
    /// substitute path for entries (it survives only on
    /// the published faces' own selection model, which is
    /// a separate standing ruling). The walk crosses unit
    /// borders the way the rows do (a cross-unit binding
    /// files under its source unit, so a neighbour in
    /// another unit pulls that unit's related rows in).
    /// The anchor itself is always a member; a version
    /// with no binding rows is its own singleton set.
    pub fn bound_version_set(&self, version_id: &str) -> Vec<VersionRec> {
        let anchor = match self.get_version(version_id) {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        };
        let anchor_unit = self
            .get_rendition(&anchor.rendition_id)
            .map(|r| r.unit_id)
            .unwrap_or_default();
        let mut members: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        members.insert(version_id.to_string());
        let mut visited_units: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut unit_queue: Vec<String> = vec![anchor_unit];
        while let Some(unit_id) = unit_queue.pop() {
            if unit_id.is_empty() || !visited_units.insert(unit_id.clone()) {
                continue;
            }
            let rows = self
                .list_related_page_bindings(&unit_id)
                .unwrap_or_default();
            for row in &rows {
                if row.kind == "missing" || row.to_slot < 0 {
                    continue;
                }
                let (a, b) = (&row.from_version_id, &row.to_version_id);
                let linked = members.contains(a) || members.contains(b);
                if !linked {
                    continue;
                }
                for vid in [a, b] {
                    if members.insert(vid.clone()) {
                        if let Ok(v) = self.get_version(vid) {
                            if let Ok(r) = self.get_rendition(&v.rendition_id) {
                                if !visited_units.contains(&r.unit_id) {
                                    unit_queue.push(r.unit_id);
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut out: Vec<VersionRec> = members
            .iter()
            .filter_map(|id| self.get_version(id).ok())
            .collect();
        out.sort_by(|a, b| {
            a.created_ms
                .cmp(&b.created_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    /// The base version of a binding set (基准版本， user
    /// ruling 2026-12-05 01:37): the member whose language
    /// stands EARLIEST in the base-language order
    /// (`base_lang_order` — the independent ranking, NOT
    /// the content priority), computed live from the set's
    /// current membership, never stored on any entry.
    /// Within the winning language, a published member
    /// outranks an unpublished one, then the higher
    /// number, then the newer row. This is the version an
    /// entry presents (under the missing-translation mark)
    /// when its set holds no member in the presentation
    /// language.
    pub fn set_base_version(&self, set: &[VersionRec]) -> Option<VersionRec> {
        let order = self.base_lang_order();
        let rank = |v: &VersionRec| {
            let lang = self.binding_lang_of(&v.id);
            order.iter().position(|c| c == &lang).unwrap_or(usize::MAX)
        };
        set.iter()
            .min_by(|a, b| {
                rank(a)
                    .cmp(&rank(b))
                    .then_with(|| (b.status == "normal").cmp(&(a.status == "normal")))
                    .then_with(|| {
                        let sa = crate::semver::SemVer::parse(&b.semver)
                            .unwrap_or(crate::semver::SemVer::new(0, 0, 0));
                        let sb = crate::semver::SemVer::parse(&a.semver)
                            .unwrap_or(crate::semver::SemVer::new(0, 0, 0));
                        sa.cmp(&sb)
                    })
                    .then_with(|| b.created_ms.cmp(&a.created_ms))
            })
            .cloned()
    }

    /// The base-version fallback of a switch that cannot
    /// land (user ruling 2026-12-05 01:37): when the
    /// source version's binding set holds NO published
    /// member in the target language, the entry presents
    /// the set's BASE version instead of merely standing
    /// in its own language — its pages mapped onto the
    /// base version's pages by position (counterpart
    /// versions are page-parallel by the block model's
    /// construction), every pair marked missing so the
    /// face wears the 缺译 mark. Returns the fallback's
    /// home, the presentation entry (a Locked entry on
    /// the base version wearing the base language), the
    /// pairs, and the source pages the base version is
    /// too short to cover. None when the set's base
    /// version IS the source, or stands unpublished — a
    /// draft base is the entry's own pinned side already,
    /// never a fallback for itself.
    fn switch_base_fallback(
        &self,
        src: &VersionRec,
        page_ids: &[String],
        target: &str,
    ) -> Option<(PageHome, crate::model::IndexEntry, Vec<LangSwitchPair>, Vec<String>)> {
        let set = self.bound_version_set(&src.id);
        if set
            .iter()
            .any(|v| v.status == "normal" && self.binding_lang_of(&v.id) == target)
        {
            return None;
        }
        let base = self.set_base_version(&set)?;
        if base.id == src.id || base.status != "normal" {
            return None;
        }
        let base_unit = self
            .get_rendition(&base.rendition_id)
            .map(|r| r.unit_id)
            .unwrap_or_default();
        let mut pairs: Vec<LangSwitchPair> = Vec::new();
        let mut slots: Vec<String> = Vec::new();
        let mut uncovered: Vec<String> = Vec::new();
        for (i, pid) in page_ids.iter().enumerate() {
            let to = base
                .pages
                .get(i)
                .map(|p| p.id.clone())
                .unwrap_or_default();
            if to.is_empty() {
                uncovered.push(pid.clone());
            } else {
                slots.push(to.clone());
            }
            pairs.push(LangSwitchPair {
                from_page_id: pid.clone(),
                to_page_id: to.clone(),
                to_slot: if to.is_empty() { -1 } else { i as i64 },
                marked_missing: true,
                backtracked: false,
                via_page_id: String::new(),
            });
        }
        if slots.is_empty() {
            return None;
        }
        let entry = crate::model::IndexEntry {
            unit_id: crate::model::Id(base_unit.clone()),
            rendition_id: crate::model::Id(base.rendition_id.clone()),
            lang: self.binding_lang_of(&base.id),
            policy: crate::model::EntryPolicy::Locked {
                version_id: crate::model::Id(base.id.clone()),
            },
            locked_semver: Some(base.semver.clone()),
            excerpt_slots: Some(slots),
            provisional: None,
        };
        let home = PageHome {
            unit_id: base_unit,
            rendition_id: base.rendition_id.clone(),
            version_id: base.id.clone(),
            semver: base.semver.clone(),
            page_count: base.page_count,
        };
        Some((home, entry, pairs, uncovered))
    }

    /// The head of ONE language line of a module form
    /// (pin-by-number model, user ruling 2026-12-05
    /// 13:51): the newest NUMBERED published version
    /// whose effective language (`binding_lang_of`) is
    /// `lang`, among the versions of every rendition of
    /// the unit carrying `form`. "Newest" is the version
    /// line's own order — highest number first, the
    /// newer row on a tie — read off `list_versions`'
    /// standing order per rendition (its first matching
    /// candidate is that rendition's head for the
    /// language) and compared across renditions. Only
    /// formally published (normal) versions count:
    /// follow-latest and its presentation follow
    /// published versions only (audit M2 — the home
    /// resolver's rule), and a normal version is a
    /// numbered one by construction. A language the
    /// module does not hold has no head. This is the
    /// ONE head function: the home resolver calls it
    /// with the entry's own language, the switch
    /// resolution with the presented one.
    pub fn language_line_head(
        &self,
        unit_id: &str,
        form: &str,
        lang: &str,
    ) -> Option<VersionRec> {
        let renditions = self.list_renditions(unit_id).ok()?;
        let mut best: Option<VersionRec> = None;
        for r in &renditions {
            if r.form != form {
                continue;
            }
            let versions = self.list_versions(&r.id).ok()?;
            for v in versions {
                if v.status != "normal" || self.binding_lang_of(&v.id) != lang {
                    continue;
                }
                let better = match &best {
                    None => true,
                    Some(b) => {
                        let sv = crate::semver::SemVer::parse(&v.semver)
                            .unwrap_or(crate::semver::SemVer::new(0, 0, 0));
                        let sb = crate::semver::SemVer::parse(&b.semver)
                            .unwrap_or(crate::semver::SemVer::new(0, 0, 0));
                        sv > sb || (sv == sb && v.created_ms > b.created_ms)
                    }
                };
                if better {
                    best = Some(v);
                }
                break;
            }
        }
        best
    }

    /// Every language line head of a module form: one
    /// (language, head) pair per language the module
    /// holds a published numbered version in, in
    /// discovery order. The follow-latest presentation
    /// ranks this set when the presented language has
    /// no head of its own.
    fn language_line_heads(
        &self,
        unit_id: &str,
        form: &str,
    ) -> Vec<(String, VersionRec)> {
        let mut langs: Vec<String> = Vec::new();
        if let Ok(renditions) = self.list_renditions(unit_id) {
            for r in &renditions {
                if r.form != form {
                    continue;
                }
                if let Ok(versions) = self.list_versions(&r.id) {
                    for v in &versions {
                        if v.status != "normal" {
                            continue;
                        }
                        let lang = self.binding_lang_of(&v.id);
                        if !lang.is_empty() && !langs.contains(&lang) {
                            langs.push(lang);
                        }
                    }
                }
            }
        }
        langs
            .into_iter()
            .filter_map(|lang| {
                self.language_line_head(unit_id, form, &lang)
                    .map(|head| (lang, head))
            })
            .collect()
    }

    /// What a follow-latest entry presents in `target`
    /// (user ruling 2026-12-05 13:51), read off the
    /// module's standing line heads: the target
    /// language's own head, bindings playing no part —
    /// or, when the module holds no version in the
    /// target language, the head of the highest-ranked
    /// language it DOES hold, with the bool saying the
    /// presentation fell back (the face marks it 缺译).
    /// The ranking is the base-language order — the one
    /// standing caliber for missing-translation
    /// fallback (user ruling 2026-12-05 01:37), shared
    /// with the binding set's base version so the two
    /// layers never disagree about what stands in.
    /// None when the module holds no published numbered
    /// version at all.
    fn follow_latest_present(
        heads: &[(String, VersionRec)],
        target: &str,
        order: &[String],
    ) -> Option<(VersionRec, bool)> {
        if let Some((_, head)) = heads.iter().find(|(lang, _)| lang == target) {
            return Some((head.clone(), false));
        }
        let mut ranked: Vec<&(String, VersionRec)> = heads.iter().collect();
        ranked.sort_by(|(la, _), (lb, _)| {
            let ra = order.iter().position(|c| c == la).unwrap_or(usize::MAX);
            let rb = order.iter().position(|c| c == lb).unwrap_or(usize::MAX);
            ra.cmp(&rb).then_with(|| la.cmp(lb))
        });
        ranked.first().map(|(_, head)| (head.clone(), true))
    }

    /// Whole-index / whole-showroom language switching
    /// (langswitch line A, user ruling 2026-12-03): resolve
    /// a batch of entry page sets against one target
    /// language. Counterparts resolve from the EXPLICIT
    /// bindings only (user ruling 2026-12-05 01:37: entry
    /// resolution reads the binding set, never a
    /// positional derivation): (1) the page bindings
    /// themselves; (2) the version-history backtrack over
    /// those bindings (line A2). When neither layer lands
    /// the entry and its binding set holds no published
    /// member in the target language, the entry falls back
    /// to the set's BASE version (see
    /// `switch_base_fallback`) under the missing mark. The
    /// available-language union names the entries' own
    /// languages and every language a binding row reaches.
    /// Each item names the version its entry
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
    /// A page no binding layer reaches stays missing —
    /// there is no positional derivation anymore (the
    /// 2026-12-05 set model retired it); the entry-level
    /// base fallback above is the only soft landing.
    /// An item flagged `follow_latest` never reaches
    /// that walk (pin-by-number model, user ruling
    /// 2026-12-05 13:51): a follow-latest entry presents
    /// the target language's OWN line head of its module
    /// (see `language_line_head`) — zh head 2.3, en head
    /// 2.1 and ko head 5.6 standing unbound in one module
    /// present 2.3 / 2.1 / 5.6 as the presentation
    /// language moves — and when the module holds no
    /// version in the target language, the
    /// highest-ranked head it does hold stands in under
    /// the missing mark, in the base fallback's result
    /// shape. Bindings neither grant nor gate any of it.
    /// An entry switches whole or not at all — its switched
    /// form is one Locked entry on the shared home
    /// version — and a page with no counterpart, or whose
    /// counterpart has no published home, keeps the whole
    /// entry in its own language and is named in
    /// `missing_pages`; no item ever fails the batch.
    /// The kept shortcut (the fed version's own language
    /// already is the target) is vetoed by counterpart
    /// evidence (`has_counterpart_evidence`): a stamp can
    /// disagree with its pages, and a bound counterpart
    /// must never be short-circuited unheard. Best-effort
    /// throughout, like the home resolver: a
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
            // The union names bound languages only (user
            // ruling 2026-12-05 01:37): a language the
            // block merely HOLDS, with no binding row
            // reaching it, is not switchable surface for
            // an entry. What names a language here: the
            // entry's own, every language of its explicit
            // BINDING SET (the set is the entry's
            // counterpart truth), and — in the homes loop
            // below — the language of every home a page
            // actually lands on, backtrack borrowings
            // included.
            for member in self.bound_version_set(&src.id) {
                let member_lang = self.binding_lang_of(&member.id);
                note_available(&mut available, &member_lang);
            }
            // A follow-latest item's switchable surface is
            // wider (pin-by-number model, user ruling
            // 2026-12-05 13:51): it presents in EVERY
            // language its module holds a line head in —
            // bindings neither grant nor gate that — so
            // every head language joins the union, and the
            // heads themselves are computed once here for
            // the presentation branch below.
            let follow_heads: Vec<(String, VersionRec)> = if item.follow_latest {
                let heads = self
                    .get_rendition(&src.rendition_id)
                    .map(|r| self.language_line_heads(&r.unit_id, &r.form))
                    .unwrap_or_default();
                for (lang, _) in &heads {
                    note_available(&mut available, lang);
                }
                heads
            } else {
                Vec::new()
            };
            let page_ids: Vec<String> = item
                .pages
                .clone()
                .unwrap_or_else(|| src.pages.iter().map(|p| p.id.clone()).collect())
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect();
            // The Kept shortcut — with the counterpart-
            // evidence veto (user ruling 2026-12-03): the
            // shortcut reads the fed version's own
            // effective language alone, and a version's
            // stamp can disagree with its pages (a version
            // born in a target-language rendition can hold
            // source-language pages and still wear the
            // target stamp), so a standing counterpart
            // must not be short-circuited away unheard.
            // When any of the entry's pages carries
            // counterpart evidence for the target
            // language (`has_counterpart_evidence`), the
            // entry falls through to the full resolution
            // below; the shortcut stands only when the
            // resolution provably has nothing to reach.
            // The check runs on would-be-kept items only
            // and is existence-only; the no-target
            // harvest probe never vetoes.
            let mut keep = target.is_empty() || target == own_lang;
            if keep && !target.is_empty() {
                let evidence = {
                    let rows = rows_cache
                        .entry(src_unit.clone())
                        .or_insert_with(|| {
                            self.list_related_page_bindings(&src_unit)
                                .unwrap_or_default()
                        });
                    self.has_counterpart_evidence(rows, &src, &page_ids, &target)
                };
                if evidence {
                    keep = false;
                }
            }
            if keep {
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
            if item.follow_latest {
                // Follow-latest presentation (pin-by-number
                // model, user ruling 2026-12-05 13:51):
                // the entry presents the TARGET language's
                // own line head of its module — never a
                // bound counterpart of the home head, and
                // never gated by bindings at all. The
                // counterpart walk below is the pinned
                // caliber and does not run for this item.
                // Pages map onto the head's pages by
                // position (the base fallback's shape):
                // a plain landing leaves the pairs
                // unmarked; a fallback landing — the
                // module holds nothing in the target
                // language, so the highest-ranked head it
                // does hold stands in — marks every pair,
                // and the result rides the "missing" state
                // with the fallback's home, exactly the
                // binding set's base-fallback shape, so
                // the faces read both layers identically.
                let order = self.base_lang_order();
                match Self::follow_latest_present(&follow_heads, &target, &order) {
                    Some((head, fell_back)) if head.id != src.id => {
                        let head_unit = self
                            .get_rendition(&head.rendition_id)
                            .map(|r| r.unit_id)
                            .unwrap_or_default();
                        let head_pages: Vec<String> =
                            head.pages.iter().map(|p| p.id.clone()).collect();
                        let mut pairs: Vec<LangSwitchPair> = Vec::new();
                        let mut excerpt: Vec<String> = Vec::new();
                        let mut uncovered: Vec<String> = Vec::new();
                        for (i, pid) in page_ids.iter().enumerate() {
                            let to = head_pages
                                .get(i)
                                .cloned()
                                .unwrap_or_default();
                            if to.is_empty() {
                                uncovered.push(pid.clone());
                            } else {
                                excerpt.push(to.clone());
                            }
                            pairs.push(LangSwitchPair {
                                from_page_id: pid.clone(),
                                to_page_id: to.clone(),
                                to_slot: if to.is_empty() {
                                    -1
                                } else {
                                    i as i64
                                },
                                marked_missing: fell_back,
                                backtracked: false,
                                via_page_id: String::new(),
                            });
                        }
                        let entry = crate::model::IndexEntry {
                            unit_id: crate::model::Id(head_unit.clone()),
                            rendition_id: crate::model::Id(
                                head.rendition_id.clone(),
                            ),
                            lang: if fell_back {
                                self.binding_lang_of(&head.id)
                            } else {
                                target.clone()
                            },
                            policy: crate::model::EntryPolicy::Locked {
                                version_id: crate::model::Id(head.id.clone()),
                            },
                            locked_semver: Some(head.semver.clone()),
                            excerpt_slots: Some(excerpt),
                            provisional: None,
                        };
                        let home = PageHome {
                            unit_id: head_unit,
                            rendition_id: head.rendition_id.clone(),
                            version_id: head.id.clone(),
                            semver: head.semver.clone(),
                            page_count: head.page_count,
                        };
                        if fell_back {
                            results.push(LangSwitchEntryResult {
                                state: "missing".into(),
                                entry: Some(entry),
                                home: Some(home),
                                pairs,
                                missing_pages: uncovered,
                                scattered: false,
                            });
                        } else {
                            results.push(LangSwitchEntryResult {
                                state: "bound".into(),
                                entry: Some(entry),
                                home: Some(home),
                                pairs,
                                missing_pages: Vec::new(),
                                scattered: false,
                            });
                        }
                        continue;
                    }
                    Some((_, true)) => {
                        // The highest-ranked head the module
                        // holds IS the fed version itself:
                        // the entry stands in its own
                        // language under the mark — a plain
                        // missing result whose pairs say
                        // marked, the standing shape for a
                        // fallback that lands on the source.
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
                                marked_missing: true,
                                backtracked: false,
                                via_page_id: String::new(),
                            })
                            .collect();
                        results.push(LangSwitchEntryResult {
                            state: "missing".into(),
                            entry: None,
                            home: None,
                            pairs,
                            missing_pages: page_ids.clone(),
                            scattered: false,
                        });
                        continue;
                    }
                    _ => {}
                }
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
                // No third layer (user ruling 2026-12-05
                // 01:37): a page no binding row — direct or
                // historical — speaks for has NO counterpart
                // for entry resolution, however the block
                // around it is populated. The entry-level
                // base-version fallback below is the only
                // landing left, and it is a set fact, not a
                // positional guess.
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
                // A landed home names its language for the
                // union: the entry can be presented in it,
                // whether the page reached it by a direct
                // row or by the backtrack's borrowing.
                if let Some(h) = &h {
                    let home_lang = self.binding_lang_of(&h.version_id);
                    note_available(&mut available, &home_lang);
                }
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
                // Base-version fallback (user ruling
                // 2026-12-05 01:37): the set holds no
                // published member in the target language,
                // so the entry presents the set's base
                // version under the missing mark instead of
                // standing bare. The state stays "missing" —
                // the face's mark vocabulary is unchanged —
                // but the result now carries the fallback's
                // home and presentation entry.
                if let Some((home, entry, fb_pairs, uncovered)) =
                    self.switch_base_fallback(&src, &page_ids, &target)
                {
                    results.push(LangSwitchEntryResult {
                        state: "missing".into(),
                        entry: Some(entry),
                        home: Some(home),
                        pairs: fb_pairs,
                        missing_pages: uncovered,
                        scattered: false,
                    });
                    continue;
                }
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
                // Scattered across homes: the same base
                // fallback question as the plain missing
                // case (it answers only when the set holds
                // no published member in the target
                // language at all — a scattered landing
                // means some member DOES stand there, so
                // this normally declines and the scattered
                // result stands).
                if let Some((home, entry, fb_pairs, uncovered)) =
                    self.switch_base_fallback(&src, &page_ids, &target)
                {
                    results.push(LangSwitchEntryResult {
                        state: "missing".into(),
                        entry: Some(entry),
                        home: Some(home),
                        pairs: fb_pairs,
                        missing_pages: uncovered,
                        scattered: false,
                    });
                    continue;
                }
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
                provisional: None,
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

    /// Published-face language switching (user model
    /// 2026-12-04 01:01, extended to published showroom
    /// decks 01:04, marking corrected 01:09): a published
    /// deck's entries were pinned as a SET of language
    /// versions at publish time — one publication is the
    /// same set of blocks in every language line — so
    /// viewing the publication in another language
    /// re-presents it through that language's line of each
    /// entry's OWN block. The selection is version-level
    /// and reads NO page bindings: the publish set is the
    /// whole truth for a published face, and binding rows
    /// (with their missing marks) are working-face
    /// correction tools that never veto here. Per entry,
    /// anchored on the version the publication pinned:
    /// (1) the block's published version in the target
    /// language carrying the anchor's own number;
    /// (2) else the target line's published version whose
    /// number is CLOSEST to the anchor's (component-wise
    /// distance, ties to the higher number) — the line may
    /// have gained that language only after the
    /// publication, and a later, nearer number still
    /// belongs to the same publication's set;
    /// (3) else, when the block holds NO published version
    /// in the target language at all, the same selection
    /// over the priority-first language's line — a
    /// substitute presentation, and the result says so:
    /// its entry wears the priority language and its pairs
    /// carry `marked_missing`, so the face marks it 缺译
    /// exactly like a working face marks a kept entry
    /// (user ruling 2026-12-04 01:09: the mark stands on
    /// published faces too; only the selection differs);
    /// (4) else the anchor itself, reported "missing" —
    /// the face keeps the pinned pages in place under the
    /// same 缺译 mark. A chosen version that cannot cover
    /// the entry's page slots (a shorter line) is no
    /// landing at all and the chain falls through to the
    /// next step. Presentation only: nothing is written,
    /// no pin or record moves. An empty target delegates
    /// to `lang_switch_resolve` — the harvest probe's
    /// union (bindings included) stays exactly the
    /// working face's.
    pub fn lang_switch_resolve_published(
        &self,
        items: &[LangSwitchItem],
        target_lang: &str,
        priority_lang: &str,
    ) -> LangSwitchOutcome {
        let target = crate::store::lang_code_of(target_lang);
        if target.is_empty() {
            return self.lang_switch_resolve(items, target_lang);
        }
        let priority = crate::store::lang_code_of(priority_lang);
        let mut available: Vec<String> = Vec::new();
        let mut results: Vec<LangSwitchEntryResult> = Vec::new();
        let mut block_cache: std::collections::HashMap<
            String,
            Vec<(VersionRec, String)>,
        > = std::collections::HashMap::new();
        let mut form_cache: std::collections::HashMap<String, String> =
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
            let block = block_cache
                .entry(src_unit.clone())
                .or_insert_with(|| self.block_versions(&src_unit));
            for (_, held_lang) in block.iter() {
                note_available(&mut available, held_lang);
            }
            let page_ids: Vec<String> = item
                .pages
                .clone()
                .unwrap_or_else(|| src.pages.iter().map(|p| p.id.clone()).collect())
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect();
            if target == own_lang || page_ids.is_empty() {
                results.push(Self::published_kept_result(&src, &src_unit, &page_ids));
                continue;
            }
            let anchor_form = form_cache
                .entry(src.rendition_id.clone())
                .or_insert_with(|| {
                    self.get_rendition(&src.rendition_id)
                        .map(|r| r.form)
                        .unwrap_or_default()
                })
                .clone();
            // Steps (1)+(2): the target language's own line.
            let mut landed = self
                .published_pick(block, &target, &src, &anchor_form, &mut form_cache)
                .and_then(|chosen| {
                    self.published_land(
                        &src,
                        &src_unit,
                        &page_ids,
                        chosen,
                        &target,
                        false,
                    )
                });
            // Step (3): the priority-first language's line
            // stands in — a substitute, marked as one.
            if landed.is_none() && !priority.is_empty() && priority != target {
                landed = self
                    .published_pick(block, &priority, &src, &anchor_form, &mut form_cache)
                    .and_then(|chosen| {
                        self.published_land(
                            &src,
                            &src_unit,
                            &page_ids,
                            chosen,
                            &priority,
                            true,
                        )
                    });
            }
            // Step (4): nothing else can stand in — the
            // pinned pages stay, under the missing mark.
            results.push(landed.unwrap_or_else(|| LangSwitchEntryResult {
                state: "missing".into(),
                entry: None,
                home: None,
                pairs: page_ids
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
                        marked_missing: true,
                        backtracked: false,
                        via_page_id: String::new(),
                    })
                    .collect(),
                missing_pages: page_ids.clone(),
                scattered: false,
            }));
        }
        LangSwitchOutcome {
            lang: target,
            entries: results,
            available_langs: available,
        }
    }

    /// The published selection over one language line of a
    /// block: the line's published (`normal`) version
    /// carrying the anchor's own number when the line has
    /// it, else the line's published version CLOSEST to
    /// the anchor's number — component-wise distance
    /// (|Δmajor|, |Δminor|, |Δpatch|) compared
    /// lexicographically, so a major step outweighs any
    /// minor distance; ties go to the higher number, and
    /// an exact-number tie goes to the anchor's own form
    /// first (counterpart lines are born in the anchor's
    /// form), then to the block's standing order
    /// (newest first). An anchor or candidate whose
    /// number does not parse can only ever match exactly.
    fn published_pick<'a>(
        &self,
        block: &'a [(VersionRec, String)],
        lang: &str,
        anchor: &VersionRec,
        anchor_form: &str,
        form_cache: &mut std::collections::HashMap<String, String>,
    ) -> Option<&'a VersionRec> {
        let anchor_num = crate::semver::SemVer::parse(&anchor.semver).ok();
        let mut best: Option<(
            &VersionRec,
            (u64, u64, u64),
            bool,
            Option<crate::semver::SemVer>,
        )> = None;
        for (v, held_lang) in block {
            if held_lang != lang || v.status != "normal" {
                continue;
            }
            let cand_num = crate::semver::SemVer::parse(&v.semver).ok();
            let dist = if v.semver == anchor.semver {
                (0, 0, 0)
            } else {
                match (anchor_num, cand_num) {
                    (Some(a), Some(b)) => (
                        a.major.abs_diff(b.major),
                        a.minor.abs_diff(b.minor),
                        a.patch.abs_diff(b.patch),
                    ),
                    _ => continue,
                }
            };
            let form = form_cache
                .entry(v.rendition_id.clone())
                .or_insert_with(|| {
                    self.get_rendition(&v.rendition_id)
                        .map(|r| r.form)
                        .unwrap_or_default()
                })
                .clone();
            let same_form = form == anchor_form;
            let better = match &best {
                None => true,
                Some((_, bd, bf, bn)) => {
                    let higher = match (cand_num, bn) {
                        (Some(a), Some(b)) => a > *b,
                        _ => false,
                    };
                    dist < *bd
                        || (dist == *bd && same_form && !bf)
                        || (dist == *bd && same_form == *bf && higher)
                }
            };
            if better {
                best = Some((v, dist, same_form, cand_num));
            }
        }
        best.map(|(v, _, _, _)| v)
    }

    /// Land an entry on a chosen published counterpart:
    /// the entry's pages pair positionally with the
    /// chosen version's pages at the same slots (the
    /// standing block derivation — versions of one block
    /// are counterparts page for page). None when any
    /// page has no slot in the source or the chosen
    /// version is too short to cover it: a partial
    /// landing is no landing, and the caller falls
    /// through to the next step of the chain.
    /// `substitute` marks the pairs (and, via the
    /// entry's language, the face's 缺译 mark) when the
    /// chosen version stands in for a language the block
    /// does not hold at all.
    fn published_land(
        &self,
        src: &VersionRec,
        src_unit: &str,
        page_ids: &[String],
        chosen: &VersionRec,
        chosen_lang: &str,
        substitute: bool,
    ) -> Option<LangSwitchEntryResult> {
        let mut pairs: Vec<LangSwitchPair> = Vec::new();
        let mut excerpt: Vec<String> = Vec::new();
        for pid in page_ids {
            let slot = src.pages.iter().position(|p| &p.id == pid)?;
            let cp = chosen.pages.get(slot)?;
            if cp.id.is_empty() {
                return None;
            }
            excerpt.push(cp.id.clone());
            pairs.push(LangSwitchPair {
                from_page_id: pid.clone(),
                to_page_id: cp.id.clone(),
                to_slot: slot as i64,
                marked_missing: substitute,
                backtracked: false,
                via_page_id: String::new(),
            });
        }
        let entry = crate::model::IndexEntry {
            unit_id: crate::model::Id(src_unit.to_string()),
            rendition_id: crate::model::Id(chosen.rendition_id.clone()),
            lang: chosen_lang.to_string(),
            policy: crate::model::EntryPolicy::Locked {
                version_id: crate::model::Id(chosen.id.clone()),
            },
            locked_semver: Some(chosen.semver.clone()),
            excerpt_slots: Some(excerpt),
            provisional: None,
        };
        Some(LangSwitchEntryResult {
            state: "bound".into(),
            entry: Some(entry),
            home: Some(PageHome {
                unit_id: src_unit.to_string(),
                rendition_id: chosen.rendition_id.clone(),
                version_id: chosen.id.clone(),
                semver: chosen.semver.clone(),
                page_count: chosen.page_count,
            }),
            pairs,
            missing_pages: Vec::new(),
            scattered: false,
        })
    }

    /// The kept result of the published resolution: the
    /// entry already stands in the target language (or
    /// names no pages) — identity pairs onto the pinned
    /// version itself, exactly the working resolution's
    /// kept shape, and never marked.
    fn published_kept_result(
        src: &VersionRec,
        src_unit: &str,
        page_ids: &[String],
    ) -> LangSwitchEntryResult {
        LangSwitchEntryResult {
            state: "kept".into(),
            entry: None,
            home: Some(PageHome {
                unit_id: src_unit.to_string(),
                rendition_id: src.rendition_id.clone(),
                version_id: src.id.clone(),
                semver: src.semver.clone(),
                page_count: src.page_count,
            }),
            pairs: page_ids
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
                .collect(),
            missing_pages: Vec::new(),
            scattered: false,
        }
    }

    /// The historical snapshot face's language
    /// counterpart of one as-of anchor version (user
    /// ruling 2026-12-04 01:01): a publish (tag) stands
    /// for the SET of a block's language versions — the
    /// stored commit pins one anchor version per entry,
    /// and the set is derived here, at view time, so a
    /// language line added after the publish still joins
    /// the set. The pick over the anchor block's standing
    /// PUBLISHED versions (status `normal`, the block
    /// harvest's own caliber) in the target language:
    /// the version carrying the anchor's own number when
    /// the line has it (versions fixed by one publish
    /// share a number), else the line's number NEAREST
    /// the anchor's (see `semver_distance`; an equal
    /// distance takes the higher number). When the block
    /// holds no published version in the target language
    /// at all, the same pick runs over the caller's
    /// first-priority language (`top_lang`) and the
    /// result comes back FLAGGED as a fallback (the
    /// fourth return element): the face presents the
    /// primary language's content as a stand-in and
    /// marks it with the standing missing-translation
    /// chip, exactly the entry wall's mark (user
    /// correction 2026-12-04 01:09 — an earlier caliber
    /// for this face carried no mark; it is void).
    /// Returns the chosen version plus its
    /// rendition's form and language; None when neither
    /// language yields a version (the caller presents
    /// the anchor row untouched, so a block that no
    /// longer exists keeps the snapshot's own
    /// not-in-library presentation). An anchor already
    /// standing in the target language is its own
    /// counterpart. Presentation only: reads standing
    /// versions, writes nothing, and the publish record
    /// is never touched. The entry wall's resolver above
    /// is a different instrument (page-level bindings;
    /// same number, else the line's LATEST) and is
    /// deliberately not reused for the pick — only its
    /// block harvest (`block_versions`) and language
    /// truth (`binding_lang_of`) are shared, so the two
    /// faces' selection calibers stand side by side
    /// without bending each other.
    pub fn snapshot_lang_counterpart(
        &self,
        anchor_version_id: &str,
        target_lang: &str,
        top_lang: &str,
    ) -> Option<(VersionRec, String, String, bool)> {
        let target = crate::store::lang_code_of(target_lang);
        if target.is_empty() {
            return None;
        }
        let anchor = self.get_version(anchor_version_id).ok()?;
        let anchor_rend = self.get_rendition(&anchor.rendition_id).ok()?;
        if target == self.binding_lang_of(&anchor.id) {
            return Some((
                anchor,
                anchor_rend.form.clone(),
                anchor_rend.lang.clone(),
                false,
            ));
        }
        let anchor_num = crate::semver::SemVer::parse(&anchor.semver).ok()?;
        let block = self.block_versions(&anchor_rend.unit_id);
        let pick = |lang: &str| -> Option<VersionRec> {
            let mut same: Option<VersionRec> = None;
            let mut nearest: Option<(u64, crate::semver::SemVer, VersionRec)> = None;
            for (v, held) in &block {
                if v.status != "normal" || held != lang {
                    continue;
                }
                let Ok(num) = crate::semver::SemVer::parse(&v.semver) else {
                    continue;
                };
                if num == anchor_num {
                    same = Some(v.clone());
                    break;
                }
                let dist = semver_distance(anchor_num, num);
                let better = match &nearest {
                    None => true,
                    Some((d, n, _)) => dist < *d || (dist == *d && num > *n),
                };
                if better {
                    nearest = Some((dist, num, v.clone()));
                }
            }
            same.or_else(|| nearest.map(|(_, _, v)| v))
        };
        let (chosen, fell_back) = match pick(&target) {
            Some(v) => (v, false),
            None => {
                let top = crate::store::lang_code_of(top_lang);
                if top.is_empty() || top == target {
                    return None;
                }
                (pick(&top)?, true)
            }
        };
        let rend = self.get_rendition(&chosen.rendition_id).ok()?;
        Some((chosen, rend.form.clone(), rend.lang.clone(), fell_back))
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

/// Lexicographic distance between two version numbers,
/// for the snapshot counterpart pick: the major
/// component weighs most, then minor, then patch, each
/// component's difference capped so the weighted sum
/// stays comparable across the whole range.
fn semver_distance(a: crate::semver::SemVer, b: crate::semver::SemVer) -> u64 {
    fn part(x: u64, y: u64) -> u64 {
        x.abs_diff(y).min(999_999)
    }
    part(a.major, b.major) * 1_000_000 + part(a.minor, b.minor) * 1_000 + part(a.patch, b.patch)
}
