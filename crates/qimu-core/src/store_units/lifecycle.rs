use super::*;

impl Store {
    pub fn get_version(&self, id: &str) -> SResult<VersionRec> {
        self.conn
            .query_row(
                &format!("SELECT {} FROM versions WHERE id=?1", Self::VERSION_COLS),
                params![id],
                Self::row_to_version,
            )
            .map_err(db_err)
    }

    /// Only the version's fragment content hash, without
    /// parsing the full row: the client's stage cache keys
    /// its renders on this (render-fix 2026-12-03) and asks
    /// once per stage request, where get_version's pages
    /// parse would be pure waste. The hash is the stored
    /// fragment's CAS key, so it changes exactly when the
    /// version's content changes — an overwrite save keeps
    /// the version id but lands a new fragment under a new
    /// hash. None when the version does not exist.
    pub fn version_fragment_hash(&self, id: &str) -> SResult<Option<String>> {
        match self.conn.query_row(
            "SELECT fragment_hash FROM versions WHERE id=?1",
            params![id],
            |r| r.get::<_, String>(0),
        ) {
            Ok(h) => Ok(Some(h)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(db_err(e)),
        }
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
    /// One version number per MODULE (user model 2026-12-05
    /// 13:31; the scope was the rendition until then — audit
    /// L1's "one version number per rendition"): a number
    /// names exactly one version set of the unit — a single
    /// version, or the versions bound together under it — so
    /// inserting or renumbering onto a number any version of
    /// the module already holds is refused, whichever
    /// rendition holds it, and "the latest" and every
    /// resolution stay deterministic. Stock rows minted
    /// under the old line scope keep their numbers (ruling
    /// 2026-12-05 13:46): this gate binds new assignments
    /// only. The one sanctioned way onto an occupied number
    /// is the matched publish, which takes a binding
    /// counterpart's number through its own gate in
    /// `publish_number` and never comes through here.
    pub(crate) fn check_semver_free(
        &self,
        rendition_id: &str,
        semver: SemVer,
        exclude_id: Option<&str>,
    ) -> SResult<()> {
        let clash: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM versions v JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = (SELECT unit_id FROM renditions WHERE id = ?1) AND v.major = ?2 AND v.minor = ?3 AND v.patch = ?4 AND v.id IS NOT ?5)",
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
                "该内容块已存在版本号 {semver}，不能重复使用"
            ));
        }
        Ok(())
    }

    /// The highest number held anywhere in the module that
    /// owns `rendition_id`, over every numbered row of every
    /// rendition of the unit. Unnumbered rows (the working
    /// draft and, since 2026-12-03, every draft) carry the
    /// -1 parts encoding and never count; draft rows are
    /// excluded by status as well, because a draft holds
    /// no number by the model — a numbered draft row is
    /// legacy in-session stock (pre-migration, inside an
    /// already-open store) whose stale value must not
    /// drive fresh numbering. Seam-born working rows DO
    /// hold real numbers and count. This is the base
    /// every module-scope number assignment bumps from.
    pub(crate) fn unit_max_semver(&self, rendition_id: &str) -> SResult<Option<SemVer>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT v.major, v.minor, v.patch FROM versions v JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = (SELECT unit_id FROM renditions WHERE id = ?1) AND v.major >= 0 AND v.status <> 'draft'",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![rendition_id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(a, b, c)| SemVer::new(a as u64, b as u64, c as u64))
            .max())
    }

    /// The next number for the module that owns
    /// `rendition_id`: its highest held number bumped by
    /// `inc` (0.0.0 bumped when the module holds no number
    /// yet), skipped ahead while the candidate is held
    /// anywhere in the module. The single mint every
    /// module-scope assignment goes through — independent
    /// publishes (`publish_number`) and the unbind renumber
    /// (`delete_page_binding`) alike.
    pub(crate) fn next_unit_number(
        &self,
        rendition_id: &str,
        inc: crate::semver::Increment,
        exclude_id: Option<&str>,
    ) -> SResult<SemVer> {
        let base = self
            .unit_max_semver(rendition_id)?
            .unwrap_or(SemVer::new(0, 0, 0));
        let mut cand = base.bumped(inc);
        let mut guard = 0;
        while self
            .check_semver_free(rendition_id, cand, exclude_id)
            .is_err()
        {
            cand = cand.bumped(inc);
            guard += 1;
            if guard > 10000 {
                return Err("版本号分配失败".into());
            }
        }
        Ok(cand)
    }

    /// The numbers held by the OTHER renditions of the
    /// module that owns `rendition_id` — the numbers a
    /// numbering cascade inside this rendition must never
    /// land on now that numbers are module-unique. The
    /// rendition's own rows are excluded: a cascade moves
    /// those itself and parks them on temporary numbers
    /// while it works.
    pub(crate) fn unit_foreign_numbers(
        &self,
        rendition_id: &str,
    ) -> SResult<HashSet<SemVer>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT v.major, v.minor, v.patch FROM versions v JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = (SELECT unit_id FROM renditions WHERE id = ?1) AND v.rendition_id <> ?1 AND v.major >= 0",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![rendition_id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(a, b, c)| SemVer::new(a as u64, b as u64, c as u64))
            .collect())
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
        // (The pre-transition status used to be read here
        // for the provisional settle; the mechanism retired
        // with the 2026-12-05 merge model — entries pin the
        // draft itself, so a formalization moves nothing.)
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
        // The cascade below is ONE transaction (data-
        // consistency audit F3, 2026-12-04): it used to run
        // as six bare DELETEs, so a failure at the version
        // row itself (a busy lock, an IO error) left the
        // version alive with its bindings, mounts and
        // use-selection already silently deleted — the
        // mirror image of the orphan pathology the cascade
        // exists to prevent. The guard follows
        // `split_out_language_line`'s pattern: join an
        // ambient transaction when there is one, own one
        // otherwise; an Err drops the guard and rolls the
        // whole cascade back.
        let tx = if self.conn.is_autocommit() {
            Some(self.conn.unchecked_transaction().map_err(db_err)?)
        } else {
            None
        };
        let outcome = self.delete_version_inner(id);
        match (outcome, tx) {
            (Ok(()), Some(tx)) => {
                tx.commit().map_err(db_err)?;
                Ok(())
            }
            (Ok(()), None) => Ok(()),
            (Err(e), _) => Err(e),
        }
    }

    fn delete_version_inner(&self, id: &str) -> SResult<()> {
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
        // The version's review mark dies with it too (user
        // ruling 2026-12-04): a mark is working state on the
        // version, never an audit trail.
        self.conn
            .execute(
                "DELETE FROM version_review_marks WHERE version_id=?1",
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
        // A bin row naming this version dies with it: left
        // behind, it would point at a version that no longer
        // exists, and its own purge could only refuse and
        // roll back — the orphan pathology delete_unit_rows
        // guards against at unit scale (trash-delete
        // diagnosis 2026-12-03; this arm was not covered by
        // the batch62 fix and is closed here on the same
        // principle).
        self.conn
            .execute(
                "DELETE FROM trash_items WHERE kind = 'version' AND object_id = ?1",
                params![id],
            )
            .map_err(db_err)?;
        // Entries pinning the deleted row keep their pin
        // (merge model, user ruling 2026-12-05 01:32): the
        // resolution layer's standing deletion substitution
        // presents the surviving line — no unmark pass, the
        // provisional mechanism is retired.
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
}
