use super::*;

impl Store {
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
    pub(super) fn birth_line_pos(&self, rendition_id: &str) -> SResult<Option<i64>> {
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
    /// Bump mode (independent formalization): the MODULE's
    /// next number — the highest number held anywhere in the
    /// draft's unit, across all its renditions, bumped by the
    /// selected segment (default minor) and skipped past any
    /// number the unit already holds (`next_unit_number`).
    /// Numbers are unique per module (user model 2026-12-05
    /// 13:31): one number names exactly one version set, so a
    /// new independent version takes a number no version of
    /// the module carries. The base used to be the draft's
    /// own rendition line (each line numbered independently);
    /// the scope widened to the module on 2026-12-05, for new
    /// assignments only — stock minted under the line scope
    /// keeps its numbers (ruling 2026-12-05 13:46).
    ///
    /// Matched mode (`match_version_id`, binding same-number):
    /// the number is the counterpart's, verbatim — no bump, no
    /// skip-ahead: bound counterparts share one number while
    /// the binding stands, the one sanctioned sharing under
    /// module-unique numbers. The gate admits holders that
    /// belong to the counterpart's binding set (they ARE the
    /// set the number names) and refuses an unrelated holder
    /// on any rendition the set touches, the draft's own
    /// included; holders on renditions the set does not touch
    /// are old-scope stock and do not block a binding. A
    /// counterpart without a number is refused (the caller
    /// formalizes the counterpart first and retries).
    fn publish_number(
        &self,
        rend_id: &str,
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
            let set = self.bound_version_set(partner_id);
            let set_ids: HashSet<&str> =
                set.iter().map(|v| v.id.as_str()).collect();
            let mut rend_ids: Vec<&str> =
                set.iter().map(|v| v.rendition_id.as_str()).collect();
            if !rend_ids.contains(&rend_id) {
                rend_ids.push(rend_id);
            }
            for rid in rend_ids {
                let holders: Vec<String> = self
                    .conn
                    .prepare(
                        "SELECT id FROM versions WHERE rendition_id=?1 AND major=?2 AND minor=?3 AND patch=?4 AND id<>?5",
                    )
                    .map_err(db_err)?
                    .query_map(
                        params![
                            rid,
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
                if holders.iter().any(|h| !set_ids.contains(h.as_str())) {
                    return Err(format!("该内容块已存在版本号 {cand}，不能重复使用"));
                }
            }
            return Ok(cand);
        }
        self.next_unit_number(rend_id, inc, Some(self_id))
    }

    /// The base row for an endpoint's "next number" preview /
    /// assignment: the row holding the highest NUMBERED
    /// version of the MODULE the rendition belongs to — any
    /// rendition of the unit. Since drafts are unnumbered
    /// (2026-12-03), this is in practice the module's highest
    /// published row; it exists so number computations never
    /// parse an unnumbered row's empty semver (the old
    /// `latest_version`-based computation broke exactly there
    /// once a line's newest row was an unnumbered draft). The
    /// scope is the module, not the rendition, since numbers
    /// became module-unique (2026-12-05): the endpoints that
    /// bump this base and insert the result must start from
    /// the module's highest number, or the insert's own
    /// free-number gate (`check_semver_free`, same scope)
    /// would refuse what the preview promised.
    pub fn next_number_base(
        &self,
        rendition_id: &str,
    ) -> SResult<Option<VersionRec>> {
        let Some(max) = self.unit_max_semver(rendition_id)? else {
            return Ok(None);
        };
        let id: Option<String> = self
            .conn
            .query_row(
                "SELECT v.id FROM versions v JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = (SELECT unit_id FROM renditions WHERE id = ?1) AND v.major = ?2 AND v.minor = ?3 AND v.patch = ?4 ORDER BY v.created_ms DESC, v.rowid DESC LIMIT 1",
                params![
                    rendition_id,
                    semver_part(max.major),
                    semver_part(max.minor),
                    semver_part(max.patch)
                ],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        match id {
            Some(id) => Ok(Some(self.get_version(&id)?)),
            None => Ok(None),
        }
    }

    /// Run a numbering write as one atomic, cross-process
    /// serialized unit (audit F2 / F11 / F12).
    ///
    /// The publish landings (`publish_working_draft`,
    /// `publish_draft`) compute their number by a
    /// read-check-write over the line (`publish_number` →
    /// `check_semver_free` → the landing UPDATE), and the
    /// seam inserts (`insert_working_at`,
    /// `insert_version_at_seam`) renumber a whole chain of
    /// rows through temporary million-plus numbers. Run as
    /// bare statement sequences, a failure mid-cascade
    /// left rows parked on those temporary numbers with
    /// the ledger half-written, and two processes
    /// formalizing into one line at the same moment could
    /// both pass the free-number check and mint the same
    /// published number twice — no unique index backs the
    /// check (binding same-number is a sanctioned state,
    /// so the index stays dropped on purpose).
    ///
    /// In autocommit this wraps `body` in a BEGIN
    /// IMMEDIATE transaction: the write lock is taken
    /// BEFORE the reads that feed the number computation,
    /// so a second process waits (busy_timeout) and then
    /// computes from the committed result, and any error
    /// rolls the whole unit back — temporary numbers
    /// never become visible. Inside an outer transaction
    /// the body joins it (the outer holder owns
    /// serialization), the same is_autocommit discipline
    /// the rest of the store follows. Number ASSIGNMENT
    /// rules are untouched; this only makes each
    /// assignment atomic.
    fn numbering_tx<T>(&self, body: impl FnOnce() -> SResult<T>) -> SResult<T> {
        if !self.conn.is_autocommit() {
            return body();
        }
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(db_err)?;
        match body() {
            Ok(v) => match self.conn.execute_batch("COMMIT") {
                Ok(()) => Ok(v),
                Err(e) => {
                    let _ = self.conn.execute_batch("ROLLBACK");
                    Err(db_err(e))
                }
            },
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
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
    /// stands. This is the ONE sanctioned sharing under
    /// module-unique numbers (2026-12-05): the gate in
    /// `publish_number` admits a holder of the number only
    /// when that holder belongs to the counterpart's binding
    /// set, and every other numbering path (insert, renumber,
    /// bump publish) keeps refusing duplicates through
    /// check_semver_free. A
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
        // Number compute + landing as one atomic unit (audit F11):
        // see numbering_tx. The provisional settle stays outside,
        // after the publish has committed.
        let published = self.numbering_tx(|| -> SResult<VersionRec> {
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
        })?;
        // No entry migration on formalize (merge model,
        // user ruling 2026-12-05 01:32): entries pin the
        // draft itself and resolve to this row directly —
        // the retired provisional settle has no successor.
        Ok(published)
    }

    /// Publish a draft. Drafts carry no number (user ruling
    /// 2026-12-03), so the row takes its number HERE, at
    /// publish time, by the one rule both draft forms publish
    /// by (`publish_number`): the selected segment bumped over
    /// the module's highest held number — or, with `match_version_id`,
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
        // Number compute + landing as one atomic unit (audit F11):
        // see numbering_tx. The provisional settle stays outside,
        // after the publish has committed.
        let published = self.numbering_tx(|| -> SResult<VersionRec> {
            let ver = self.get_version(version_id)?;
            if ver.status != "draft" {
                return Err("只有草稿版本可以发布".into());
            }
            let rend_id = ver.rendition_id.clone();
            let cand = self.publish_number(
                &rend_id,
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
        })?;
        // No entry migration on formalize (merge model,
        // user ruling 2026-12-05 01:32): entries pin the
        // draft itself and resolve to this row directly —
        // the retired provisional settle has no successor.
        Ok(published)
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

}


#[cfg(test)]
mod numbering_atomicity_tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{Arc, Barrier};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn store() -> (Store, PathBuf) {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-numbering-atomicity-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        store
            .conn
            .execute_batch(
                "INSERT INTO renditions(id, unit_id, form, lang) VALUES('r1', 'u1', '标准版', 'zh');",
            )
            .unwrap();
        (store, root)
    }

    /// One version row on r1 in the canonical encodings:
    /// a numbered row for a non-empty semver, the
    /// -1/-1/-1 unnumbered encoding for "".
    fn insert_version(store: &Store, id: &str, semver: &str, status: &str) {
        let parts = SemVer::parse(semver)
            .ok()
            .map(|p| {
                (
                    semver_part(p.major),
                    semver_part(p.minor),
                    semver_part(p.patch),
                )
            })
            .unwrap_or((-1, -1, -1));
        store
            .conn
            .execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) VALUES(?1,'r1',?2,?3,?4,?5,1,'tester','original',1,'',0,'[]',?6,'zh')",
                params![id, semver, parts.0, parts.1, parts.2, status],
            )
            .unwrap();
    }

    fn parked_count(store: &Store) -> i64 {
        store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM versions WHERE major >= 1000000",
                params![],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn ledger_count(store: &Store) -> i64 {
        store
            .conn
            .query_row("SELECT COUNT(*) FROM version_renumbers", params![], |r| {
                r.get(0)
            })
            .unwrap()
    }

    /// Inject a failure into a numbering cascade's
    /// second phase: any UPDATE that moves a row OFF a
    /// temporary million-plus number aborts, exactly
    /// where a crash / IO error used to strand the line
    /// (audit F2).
    fn inject_phase2_failure(store: &Store) {
        store
            .conn
            .execute_batch(
                "CREATE TRIGGER qimu_fail_phase2 BEFORE UPDATE ON versions \
                 WHEN OLD.major >= 1000000 \
                 BEGIN SELECT RAISE(ABORT, 'injected cascade failure'); END;",
            )
            .unwrap();
    }

    // --------------------------------------------------------------
    // Minimal synthetic deck builder (stored-zip), the
    // same fixture the file-layer regression tests carry,
    // so seam inserts run over genuine page entities.

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn build_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        for (name, data) in entries {
            let crc = crc32(data);
            let size = data.len() as u32;
            let offset = out.len() as u32;
            let name = name.as_bytes();
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0x21u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name);
            out.extend_from_slice(data);
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0x21u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let cd_start = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_start.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const REL_T: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    fn rels_xml(rels: &[(&str, &str, &str)]) -> String {
        let mut s = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{RELS_NS}\">"
        );
        for (id, ty, target) in rels {
            s.push_str(&format!(
                "<Relationship Id=\"{id}\" Type=\"{REL_T}/{ty}\" Target=\"{target}\"/>"
            ));
        }
        s.push_str("</Relationships>");
        s
    }

    fn slide_xml(text: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
             <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld></p:sld>"
        )
    }

    fn deck_bytes(texts: &[&str]) -> Vec<u8> {
        let n = texts.len();
        let mut ct = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
             <Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>",
        );
        for i in 1..=n {
            ct.push_str(&format!(
                "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
            ));
        }
        ct.push_str(
            "<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
             <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
             <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\
             </Types>",
        );
        let mut sld_ids = String::new();
        let mut pres_rels: Vec<(String, String, String)> = vec![(
            "rId1".into(),
            "slideMaster".into(),
            "slideMasters/slideMaster1.xml".into(),
        )];
        for i in 1..=n {
            sld_ids.push_str(&format!(
                "<p:sldId id=\"{}\" r:id=\"rId{}\"/>",
                255 + i,
                i + 1
            ));
            pres_rels.push((
                format!("rId{}", i + 1),
                "slide".into(),
                format!("slides/slide{i}.xml"),
            ));
        }
        let pres = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
             <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
             <p:sldIdLst>{sld_ids}</p:sldIdLst>\
             <p:sldSz cx=\"9144000\" cy=\"5143500\"/></p:presentation>"
        );
        let pres_rels_refs: Vec<(&str, &str, &str)> = pres_rels
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        let mut parts: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".into(), ct.into_bytes()),
            (
                "_rels/.rels".into(),
                rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")]).into_bytes(),
            ),
            ("ppt/presentation.xml".into(), pres.into_bytes()),
            (
                "ppt/_rels/presentation.xml.rels".into(),
                rels_xml(&pres_rels_refs).into_bytes(),
            ),
        ];
        for (i, text) in texts.iter().enumerate() {
            parts.push((
                format!("ppt/slides/slide{}.xml", i + 1),
                slide_xml(text).into_bytes(),
            ));
            parts.push((
                format!("ppt/slides/_rels/slide{}.xml.rels", i + 1),
                rels_xml(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")])
                    .into_bytes(),
            ));
        }
        parts.push((
            "ppt/slideLayouts/slideLayout1.xml".into(),
            "<p:sldLayout xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        parts.push((
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
            rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]).into_bytes(),
        ));
        parts.push((
            "ppt/slideMasters/slideMaster1.xml".into(),
            "<p:sldMaster xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        parts.push((
            "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
            rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]).into_bytes(),
        ));
        parts.push((
            "ppt/theme/theme1.xml".into(),
            "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        build_zip(&parts)
    }


    // --------------------------------------------------------------
    // F11: two processes publishing two drafts of one line
    // at the same moment must never mint the same number —
    // the second publisher waits on the write lock and
    // computes from the first one's committed result.

    #[test]
    fn concurrent_publish_from_two_stores_never_mints_one_number_twice() {
        let (store1, root) = store();
        insert_version(&store1, "head", "1.0.0", "normal");
        insert_version(&store1, "draft-a", "", "draft");
        insert_version(&store1, "draft-b", "", "draft");
        let store2 = Store::open(&root).unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let b1 = Arc::clone(&barrier);
        let t1 = std::thread::spawn(move || {
            b1.wait();
            store1.publish_draft("draft-a", None, "tester", Some("minor"), None)
        });
        let b2 = Arc::clone(&barrier);
        let t2 = std::thread::spawn(move || {
            b2.wait();
            store2.publish_draft("draft-b", None, "tester", Some("minor"), None)
        });
        let pa = t1.join().unwrap().expect("first publish must succeed");
        let pb = t2.join().unwrap().expect("second publish must succeed");
        assert_ne!(pa.semver, pb.semver, "one number was minted twice");
        let mut got = vec![pa.semver.clone(), pb.semver.clone()];
        got.sort();
        assert_eq!(got, vec!["1.1.0".to_string(), "1.2.0".to_string()]);
        std::fs::remove_dir_all(root).unwrap();
    }


}