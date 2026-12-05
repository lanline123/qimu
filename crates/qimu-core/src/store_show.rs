//! Showroom-side storage, split out of `store.rs` along its
//! section banners (structure audit 2026-12-01): showroom
//! publish pins, exports and attachments, assemblies, the
//! trash and submissions. Every item is an `impl Store` block;
//! the move is byte-equivalent and no call site changes.

use crate::auth::{new_id, now_ms};
use crate::model::IndexEntry;
use crate::store::*;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

impl Store {
    // ---------- showroom publish pins (unified content model F) ----------
    //
    // A showroom item is the formal, confirmed version of its
    // source index: what the pusher saw in the push summary and
    // confirmed is what the item publishes, permanently. The
    // pinned commit (showroom.commit_id) already froze the entry
    // list; the pins in `showroom_pins` freeze each entry's
    // resolved version alongside it, one version id per entry
    // position of that commit. Index-layer commits keep their
    // own policies untouched (a follow-latest entry stays
    // follow-latest in the index); the pin is consulted only at
    // the showroom boundary — display, presentation, export and
    // the guest funnel resolve through it, so the formal version
    // never drifts when a block publishes a newer version.

    /// Replace an item's whole pin set (one version id per entry
    /// position of the item's pinned commit, in entry order).
    /// Called at publish / landing time with exactly the versions
    /// the confirmation summary displayed.
    ///
    /// The replacement is atomic (pin audit N2): a savepoint
    /// wraps the delete + inserts, so a failure mid-set can no
    /// longer leave a torn set of half-old, half-missing pins —
    /// standalone callers get a transaction of their own, and
    /// callers already inside one (the landing transaction) just
    /// nest. Every row also records the commit it belongs to:
    /// the pin set and the item's pinned commit are written as
    /// one fact, and readers verify the pairing instead of
    /// applying a stale set to a newer commit by position.
    pub fn set_showroom_pins(
        &self,
        item_id: &str,
        commit_id: &str,
        version_ids: &[String],
    ) -> SResult<()> {
        self.conn
            .execute_batch("SAVEPOINT qimu_set_showroom_pins")
            .map_err(db_err)?;
        let attempt = (|| -> SResult<()> {
            self.conn
                .execute(
                    "DELETE FROM showroom_pins WHERE showroom_id=?1",
                    params![item_id],
                )
                .map_err(db_err)?;
            for (pos, vid) in version_ids.iter().enumerate() {
                self.conn
                    .execute(
                        "INSERT INTO showroom_pins(showroom_id, pos, version_id, commit_id) VALUES(?1,?2,?3,?4)",
                        params![item_id, pos as i64, vid, commit_id],
                    )
                    .map_err(db_err)?;
            }
            Ok(())
        })();
        match attempt {
            Ok(()) => {
                self.conn
                    .execute_batch("RELEASE qimu_set_showroom_pins")
                    .map_err(db_err)?;
                Ok(())
            }
            Err(e) => {
                let _ = self
                    .conn
                    .execute_batch("ROLLBACK TO qimu_set_showroom_pins");
                let _ = self.conn.execute_batch("RELEASE qimu_set_showroom_pins");
                Err(e)
            }
        }
    }

    /// An item's pins, ordered by entry position. Empty when the
    /// item predates publish pinning (legacy rows resolve exactly
    /// as they always did).
    pub fn showroom_pins(&self, item_id: &str) -> SResult<Vec<String>> {
        Ok(self
            .showroom_pin_rows(item_id)?
            .into_iter()
            .map(|(vid, _)| vid)
            .collect())
    }

    /// An item's pin rows as (version id, recorded commit id)
    /// pairs, ordered by entry position. Rows written before pin
    /// sets recorded their commit carry an empty commit id.
    pub fn showroom_pin_rows(&self, item_id: &str) -> SResult<Vec<(String, String)>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT version_id, commit_id FROM showroom_pins WHERE showroom_id=?1 ORDER BY pos",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![item_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Verify an item's pin set belongs to `commit_id` (pin
    /// audit N2). A row bound to a different commit means the
    /// item's commit and its pins were written out of step —
    /// applying that set to this commit by position would
    /// silently publish wrong versions, so it is an error, not a
    /// fallback. Rows with an empty recorded commit predate the
    /// binding and pass unverifiable (the declared legacy seam).
    fn check_pin_commit(&self, item_id: &str, commit_id: &str) -> SResult<()> {
        let rows = self.showroom_pin_rows(item_id)?;
        if rows
            .iter()
            .any(|(_, c)| !c.is_empty() && c != commit_id)
        {
            return Err(
                "演示条目的钉版与条目版本不一致（钉版集与提交失同步），请重新推送或重新落地"
                    .into(),
            );
        }
        Ok(())
    }

    /// An entry with its policy materialized onto a pinned
    /// version: the locked-entry resolution path (including
    /// deletion substitution) then applies verbatim. The
    /// substitution anchor is the entry's own locked_semver when
    /// it carries one, else the pinned version's own number.
    fn pinned_entry(&self, entry: &IndexEntry, version_id: &str) -> IndexEntry {
        let mut eff = entry.clone();
        if eff.locked_semver.is_none() {
            eff.locked_semver = self.get_version(version_id).ok().map(|v| v.semver);
        }
        eff.policy = crate::model::EntryPolicy::Locked {
            version_id: crate::model::Id(version_id.to_string()),
        };
        eff
    }

    /// Resolve one entry the way a showroom item publishes it:
    /// with a pin for its position, the pinned version wins;
    /// without one, the entry's own policy decides (the legacy
    /// behavior for items that predate pinning).
    pub fn resolve_showroom_entry(
        &self,
        entry: &IndexEntry,
        pin: Option<&str>,
    ) -> SResult<Option<VersionRec>> {
        match pin {
            Some(vid) => self.resolve_entry_version(&self.pinned_entry(entry, vid)),
            None => self.resolve_entry_version(entry),
        }
    }

    /// A commit's entries with the item's pins applied — the
    /// entry list export / assembly consumers must resolve for
    /// this item. Entries without a pin pass through unchanged.
    pub fn pinned_commit_entries(
        &self,
        item: &ShowroomRec,
        commit: &CommitRec,
    ) -> SResult<Vec<IndexEntry>> {
        self.check_pin_commit(&item.id, &commit.id)?;
        let pins = self.showroom_pins(&item.id)?;
        Ok(commit
            .entries
            .iter()
            .enumerate()
            .map(|(pos, e)| match pins.get(pos) {
                Some(vid) => self.pinned_entry(e, vid),
                None => e.clone(),
            })
            .collect())
    }

    // ---------- exports / attachments / showroom / assemblies ----------

    pub fn insert_export(&self, rec: &ExportRec) -> SResult<()> {
        self.conn
            .execute(
                "INSERT INTO exports(id, index_id, branch, commit_id, tag, user_id, created_ms, deck_hash, page_count, kind, deck_id, manifest_json) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                params![
                    rec.id,
                    rec.index_id,
                    rec.branch,
                    rec.commit_id,
                    rec.tag,
                    rec.user_id,
                    rec.created_ms,
                    rec.deck_hash,
                    rec.page_count,
                    rec.kind,
                    rec.deck_id,
                    rec.manifest_json
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn list_exports(&self, index_id: Option<&str>) -> SResult<Vec<ExportRec>> {
        // The unfiltered list keeps its 500-row recency window
        // (it backs list faces). A per-index query must NOT be
        // windowed (audit L3): filtering after the window made
        // an index's older exports silently invisible.
        let sql = "SELECT id, index_id, branch, commit_id, tag, user_id, created_ms, deck_hash, page_count, kind, deck_id, manifest_json FROM exports";
        let row = |r: &rusqlite::Row| {
            Ok(ExportRec {
                id: r.get(0)?,
                index_id: r.get(1)?,
                branch: r.get(2)?,
                commit_id: r.get(3)?,
                tag: r.get(4)?,
                user_id: r.get(5)?,
                created_ms: r.get(6)?,
                deck_hash: r.get(7)?,
                page_count: r.get(8)?,
                kind: r.get(9)?,
                deck_id: r.get(10)?,
                manifest_json: r.get(11)?,
            })
        };
        let rows = match index_id {
            None => {
                let mut stmt = self
                    .conn
                    .prepare(&format!("{sql} ORDER BY created_ms DESC LIMIT 500"))
                    .map_err(db_err)?;
                let rows = stmt
                    .query_map([], row)
                    .map_err(db_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(db_err)?;
                rows
            }
            Some(iid) => {
                let mut stmt = self
                    .conn
                    .prepare(&format!(
                        "{sql} WHERE index_id=?1 ORDER BY created_ms DESC"
                    ))
                    .map_err(db_err)?;
                let rows = stmt
                    .query_map(params![iid], row)
                    .map_err(db_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(db_err)?;
                rows
            }
        };
        Ok(rows)
    }

    /// The export record for a manifest deck_id (editor-stripped deck
    /// recovery). Latest export wins. Queried directly (audit L3):
    /// routing through the 500-row list window made recovery of an
    /// older deck silently fail once 500 newer exports existed.
    pub fn export_by_deck_id(&self, deck_id: &str) -> SResult<Option<ExportRec>> {
        let rec = self
            .conn
            .query_row(
                "SELECT id, index_id, branch, commit_id, tag, user_id, created_ms, deck_hash, page_count, kind, deck_id, manifest_json FROM exports WHERE deck_id=?1 AND manifest_json<>'' ORDER BY created_ms DESC, rowid DESC LIMIT 1",
                params![deck_id],
                |r| {
                    Ok(ExportRec {
                        id: r.get(0)?,
                        index_id: r.get(1)?,
                        branch: r.get(2)?,
                        commit_id: r.get(3)?,
                        tag: r.get(4)?,
                        user_id: r.get(5)?,
                        created_ms: r.get(6)?,
                        deck_hash: r.get(7)?,
                        page_count: r.get(8)?,
                        kind: r.get(9)?,
                        deck_id: r.get(10)?,
                        manifest_json: r.get(11)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)?;
        Ok(rec)
    }

    pub fn insert_attachment(
        &self,
        parent_type: &str,
        parent_id: &str,
        filename: &str,
        bytes: &[u8],
        uploader: &str,
    ) -> SResult<AttachmentRec> {
        let hash = self.file_put(bytes)?;
        let id = new_id("att");
        let rec = AttachmentRec {
            id: id.clone(),
            parent_type: parent_type.into(),
            parent_id: parent_id.into(),
            filename: sanitize_attachment_filename(filename),
            hash,
            size: bytes.len() as i64,
            uploader: uploader.into(),
            created_ms: now_ms(),
        };
        self.conn
            .execute(
                "INSERT INTO attachments(id, parent_type, parent_id, filename, hash, size, uploader, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    rec.id,
                    rec.parent_type,
                    rec.parent_id,
                    rec.filename,
                    rec.hash,
                    rec.size,
                    rec.uploader,
                    rec.created_ms
                ],
            )
            .map_err(db_err)?;
        Ok(rec)
    }

    pub fn list_attachments(&self, parent_id: &str) -> SResult<Vec<AttachmentRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, parent_type, parent_id, filename, hash, size, uploader, created_ms FROM attachments WHERE parent_id=?1 ORDER BY created_ms")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![parent_id], |r| {
                Ok(AttachmentRec {
                    id: r.get(0)?,
                    parent_type: r.get(1)?,
                    parent_id: r.get(2)?,
                    filename: r.get(3)?,
                    hash: r.get(4)?,
                    size: r.get(5)?,
                    uploader: r.get(6)?,
                    created_ms: r.get(7)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn get_attachment(&self, id: &str) -> SResult<AttachmentRec> {
        self.conn
            .query_row(
                "SELECT id, parent_type, parent_id, filename, hash, size, uploader, created_ms FROM attachments WHERE id=?1",
                params![id],
                |r| {
                    Ok(AttachmentRec {
                        id: r.get(0)?,
                        parent_type: r.get(1)?,
                        parent_id: r.get(2)?,
                        filename: r.get(3)?,
                        hash: r.get(4)?,
                        size: r.get(5)?,
                        uploader: r.get(6)?,
                        created_ms: r.get(7)?,
                    })
                },
            )
            .map_err(db_err)
    }

    pub fn insert_showroom(
        &self,
        title: &str,
        intro: &str,
        source_index_id: Option<&str>,
        commit_id: Option<&str>,
        submitted_by: &str,
        state: &str,
        folder_id: Option<&str>,
        scope: &str,
    ) -> SResult<ShowroomRec> {
        let id = new_id("shr");
        let rec = ShowroomRec {
            id: id.clone(),
            title: title.into(),
            intro: intro.into(),
            source_index_id: source_index_id.map(|s| s.to_string()),
            commit_id: commit_id.map(|s| s.to_string()),
            submitted_by: submitted_by.into(),
            state: state.into(),
            created_ms: now_ms(),
            scope: scope.to_string(),
            folder_id: folder_id.map(|s| s.to_string()),
            review_note: String::new(),
            reviewed_by: String::new(),
            reviewed_ms: 0,
            canon_index_id: None,
            canon_commit_id: None,
        };
        self.conn
            .execute(
                "INSERT INTO showroom(id, title, intro, source_index_id, commit_id, submitted_by, state, created_ms, scope, folder_id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![
                    rec.id,
                    rec.title,
                    rec.intro,
                    rec.source_index_id,
                    rec.commit_id,
                    rec.submitted_by,
                    rec.state,
                    rec.created_ms,
                    rec.scope,
                    rec.folder_id
                ],
            )
            .map_err(db_err)?;
        Ok(rec)
    }

    /// Insert a showroom item anchored on a canonical module
    /// index (line SR1-a): the item publishes the index commit
    /// frozen in `canon_commit_id`, and its presentation reads
    /// the index's canonical pin board through the unified
    /// resolution chain — the legacy source/commit pair stays
    /// empty and NO legacy `showroom_pins` rows are written
    /// (the canonical counterpart is `module_index_pins`, set
    /// by the caller through `Store::set_module_index_pins`).
    /// The two anchor kinds are mutually exclusive by
    /// construction: a row carries one or neither, never both.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_showroom_canonical(
        &self,
        title: &str,
        intro: &str,
        canon_index_id: &str,
        canon_commit_id: &str,
        submitted_by: &str,
        state: &str,
        folder_id: Option<&str>,
        scope: &str,
    ) -> SResult<ShowroomRec> {
        let id = new_id("shr");
        let rec = ShowroomRec {
            id: id.clone(),
            title: title.into(),
            intro: intro.into(),
            source_index_id: None,
            commit_id: None,
            submitted_by: submitted_by.into(),
            state: state.into(),
            created_ms: now_ms(),
            scope: scope.to_string(),
            folder_id: folder_id.map(|s| s.to_string()),
            review_note: String::new(),
            reviewed_by: String::new(),
            reviewed_ms: 0,
            canon_index_id: Some(canon_index_id.to_string()),
            canon_commit_id: Some(canon_commit_id.to_string()),
        };
        self.conn
            .execute(
                "INSERT INTO showroom(id, title, intro, source_index_id, commit_id, submitted_by, state, created_ms, scope, folder_id, canon_index_id, canon_commit_id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                params![
                    rec.id,
                    rec.title,
                    rec.intro,
                    rec.source_index_id,
                    rec.commit_id,
                    rec.submitted_by,
                    rec.state,
                    rec.created_ms,
                    rec.scope,
                    rec.folder_id,
                    rec.canon_index_id,
                    rec.canon_commit_id
                ],
            )
            .map_err(db_err)?;
        Ok(rec)
    }

    /// Validate a publication scope (§7.8) for a submitter: the five
    /// tiers are free-form, a `group:<id>` must name a custom group
    /// the submitter actually belongs to (otherwise a typo would
    /// publish to a group that does not exist — visible to nobody —
    /// or, worse, to a group id guessed from a foreign row).
    /// The department tiers additionally require the submitter to
    /// sit in a department; with no department there is no range to
    /// scope to and the submission must pick something else.
    pub fn validate_showroom_scope(&self, scope: &str, submitter_id: &str) -> SResult<String> {
        if crate::store::SHOWROOM_SCOPE_TIERS.contains(&scope) {
            if scope != crate::store::SCOPE_ORG_PUBLIC
                && scope != "private"
                && self.user_dept_ids(submitter_id)?.is_empty()
            {
                return Err("你尚未归属任何部门，无法按部门范围公开".into());
            }
            return Ok(scope.to_string());
        }
        if let Some(gid) = scope.strip_prefix(crate::store::SCOPE_GROUP_PREFIX) {
            if gid.is_empty() {
                return Err("指定的群组为空".into());
            }
            let mine = self.list_custom_groups_for(submitter_id)?;
            if !mine.iter().any(|g| g["id"].as_str() == Some(gid)) {
                return Err("指定的群组不存在或你不在其中".into());
            }
            return Ok(format!("{}{}", crate::store::SCOPE_GROUP_PREFIX, gid));
        }
        Err("未知的公开范围".into())
    }

    /// Whether `folder_id` names a showroom-scope folder. A push may
    /// only file into the showroom tree — pointing at an index or
    /// library folder would put the item where no showroom face
    /// lists it.
    pub fn showroom_folder_ok(&self, folder_id: &str) -> SResult<bool> {
        Ok(self
            .list_folders_in("showroom")?
            .iter()
            .any(|f| f.id == folder_id))
    }

    /// Re-file an existing showroom item (`folder_id` empty clears it).
    /// The plaza's folder grouping reads this column now, so a
    /// client-side-only move would be overwritten on the next refresh.
    pub fn set_showroom_folder(&self, id: &str, folder_id: Option<&str>) -> SResult<()> {
        if let Some(f) = folder_id.filter(|f| !f.is_empty()) {
            if !self.showroom_folder_ok(f)? {
                return Err("目标文件夹不存在（须为演示厅目录）".into());
            }
        }
        let value = folder_id.filter(|f| !f.is_empty());
        let n = self
            .conn
            .execute(
                "UPDATE showroom SET folder_id=?2 WHERE id=?1",
                params![id, value],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("演示条目不存在".into());
        }
        Ok(())
    }

    /// Re-point a showroom row at a new source commit (a
    /// local re-submit updates the standing row's pinning in
    /// place instead of duplicating it): the title follows
    /// the source index's current name, and the caller
    /// rewrites the pins against the new commit.
    pub fn update_showroom_commit(
        &self,
        id: &str,
        title: &str,
        commit_id: &str,
    ) -> SResult<()> {
        let n = self
            .conn
            .execute(
                "UPDATE showroom SET title=?2, commit_id=?3 WHERE id=?1",
                params![id, title, commit_id],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("演示条目不存在".into());
        }
        Ok(())
    }

    /// Re-point a canon-anchored showroom row at a new frozen
    /// commit (line SR1-b): the canonical twin of
    /// `update_showroom_commit` — a canonical re-push updates
    /// the standing row's anchor in place instead of
    /// duplicating it, the title follows the index's current
    /// name, and the caller re-freezes the pin board against
    /// the new commit. The legacy `commit_id` column is never
    /// touched here, and a row without a canonical anchor is
    /// refused outright: the two anchor kinds stay mutually
    /// exclusive, so a legacy row can never gain a canonical
    /// anchor through the re-push path (or vice versa).
    pub fn update_showroom_canon_anchor(
        &self,
        id: &str,
        title: &str,
        canon_commit_id: &str,
    ) -> SResult<()> {
        let n = self
            .conn
            .execute(
                "UPDATE showroom SET title=?2, canon_commit_id=?3 WHERE id=?1 AND canon_index_id IS NOT NULL",
                params![id, title, canon_commit_id],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("演示条目不存在或不是 canonical 锚".into());
        }
        Ok(())
    }

    /// Rename a showroom row in place (the std_title's
    /// double-click rename, POST /v1/showroom/{id}/rename):
    /// the row's own title field is the deck's name — it does
    /// NOT follow the source index here (that rule belongs to
    /// re-submission, update_showroom_commit); a rename is the
    /// owner's explicit retitle of the standing row. Mirrors
    /// rename_index's shape.
    pub fn rename_showroom(&self, id: &str, title: &str, lang: Option<&str>) -> SResult<()> {
        if self.object_base_name("showroom", id)?.is_none() {
            return Err("演示条目不存在".into());
        }
        self.set_object_name("showroom", id, title, lang)
    }

    pub fn list_showroom(&self, state: Option<&str>) -> SResult<Vec<ShowroomRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, title, intro, source_index_id, commit_id, submitted_by, state, created_ms, scope, review_note, reviewed_by, reviewed_ms, folder_id, canon_index_id, canon_commit_id FROM showroom ORDER BY created_ms DESC")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ShowroomRec {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    intro: r.get(2)?,
                    source_index_id: r.get(3)?,
                    commit_id: r.get(4)?,
                    submitted_by: r.get(5)?,
                    state: r.get(6)?,
                    created_ms: r.get(7)?,
                    scope: r.get(8)?,
                    review_note: r.get(9)?,
                    reviewed_by: r.get(10)?,
                    reviewed_ms: r.get(11)?,
                    folder_id: r.get(12)?,
                    canon_index_id: r.get(13)?,
                    canon_commit_id: r.get(14)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let trashed = self.trashed_ids("showroom")?;
        let rows: Vec<ShowroomRec> = rows
            .into_iter()
            .filter(|r| !trashed.contains(&r.id))
            .collect();
        Ok(match state {
            None => rows,
            Some(s) => rows.into_iter().filter(|r| r.state == s).collect(),
        })
    }

    /// Record a review decision (approval queue): the new state plus
    /// who decided, when, and the note (the rejection reason, which
    /// the prototype requires to travel back to the submitter).
    pub fn review_showroom(
        &self,
        id: &str,
        state: &str,
        note: &str,
        reviewed_by: &str,
    ) -> SResult<()> {
        // Showroom state is a closed vocabulary (audit L2);
        // the two-gate chain's pending states belong to it
        // (relay-model DESIGN §2.3).
        if !matches!(
            state,
            "pending_dept" | "pending_admin" | "live" | "rejected"
        ) {
            return Err(format!("未知的演示状态：{state}"));
        }
        let n = self
            .conn
            .execute(
                "UPDATE showroom SET state=?2, review_note=?3, reviewed_by=?4, reviewed_ms=?5 WHERE id=?1",
                params![id, state, note, reviewed_by, now_ms()],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("演示条目不存在".into());
        }
        Ok(())
    }

    pub fn set_showroom_state(&self, id: &str, state: &str) -> SResult<()> {
        // Same closed vocabulary as review_showroom (audit L2).
        if !matches!(
            state,
            "pending_dept" | "pending_admin" | "live" | "rejected"
        ) {
            return Err(format!("未知的演示状态：{state}"));
        }
        let n = self
            .conn
            .execute(
                "UPDATE showroom SET state=?2 WHERE id=?1",
                params![id, state],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("演示条目不存在".into());
        }
        Ok(())
    }

    /// Personal reorder copy (N4, user ruling 2026-11-25):
    /// materialize a reordered page sequence of some deck as a
    /// NEW showroom item owned by `submitted_by` — the ruling is
    /// "调整只动自己": the source item and its pins are never
    /// written; the copy is new rows only. The flattened order
    /// cannot be expressed by reordering the source item's
    /// entries (a permutation can cut across blocks), so the
    /// copy gets its own personal index: one commit whose
    /// entries are one Locked entry per maximal run of
    /// consecutive pages of the same version, each entry's
    /// excerpt slots naming its pages in the new order
    /// (`excerpt_positions` resolves tokens in the order given,
    /// so the run's page order is the token order; a page that
    /// repeats inside one run starts a new entry, because one
    /// entry's resolution dedups repeated tokens). The item
    /// points at that commit with the same versions pinned, so
    /// it publishes exactly the sequence the user arranged —
    /// the pin model's semantics, reused, not extended.
    ///
    /// `pages` is the flattened (version_id, slot) sequence in
    /// the new order. Every version must live in THIS store:
    /// callers surface the copy from this store's own showroom
    /// face, so a version held elsewhere aborts the save in the
    /// read phase, before anything is written. The write phase
    /// runs in one transaction (land_submission's shell), so a
    /// failure midway leaves no half-built copy behind.
    pub fn create_reordered_showroom_copy(
        &self,
        title: &str,
        intro: &str,
        submitted_by: &str,
        group_id: &str,
        maintainer: &str,
        pages: &[(String, usize)],
    ) -> SResult<ShowroomRec> {
        if pages.is_empty() {
            return Err("没有可另存的页面".into());
        }
        // Resolve + group (reads only): any failure here leaves
        // the store untouched.
        let mut entries: Vec<IndexEntry> = Vec::new();
        let mut pins: Vec<String> = Vec::new();
        for (version_id, slot) in pages {
            let ver = self.get_version(version_id).map_err(|_| {
                "这份演示的内容不在本地库中，副本保存在本地库，本次无法另存".to_string()
            })?;
            let page = ver.pages.get(*slot).ok_or_else(|| {
                "页序与内容不一致，请重新打开演示后再试".to_string()
            })?;
            // Page-entity tokens are position-independent; rows
            // written before page entity-ization may carry an
            // empty id, where the positional token is the only
            // name the page has (excerpt_positions reads both).
            let token = if page.id.is_empty() {
                slot.to_string()
            } else {
                page.id.clone()
            };
            let extends_last = entries.last().map_or(false, |e| {
                matches!(&e.policy, crate::model::EntryPolicy::Locked { version_id: lv } if lv.0 == ver.id)
                    && !e
                        .excerpt_slots
                        .as_ref()
                        .map(|t| t.contains(&token))
                        .unwrap_or(true)
            });
            if extends_last {
                entries
                    .last_mut()
                    .unwrap()
                    .excerpt_slots
                    .as_mut()
                    .unwrap()
                    .push(token);
            } else {
                let rend = self.get_rendition(&ver.rendition_id)?;
                entries.push(IndexEntry {
                    unit_id: crate::model::Id(rend.unit_id.clone()),
                    rendition_id: crate::model::Id(ver.rendition_id.clone()),
                    // Creation-time language stamp: the
                    // version this entry pins names its line.
                    lang: self.binding_lang_of(&ver.id),
                    policy: crate::model::EntryPolicy::Locked {
                        version_id: crate::model::Id(ver.id.clone()),
                    },
                    locked_semver: Some(ver.semver.clone()),
                    excerpt_slots: Some(vec![token]),
                    provisional: None,
                });
                pins.push(ver.id.clone());
            }
        }
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(db_err)?;
        let attempt = (|| -> SResult<ShowroomRec> {
            let index =
                self.create_index(title, None, group_id, maintainer, "company", entries)?;
            let commit_id = self
                .branch_head(&index.id, "main")?
                .ok_or_else(|| "副本索引缺少提交".to_string())?;
            let rec = self.insert_showroom(
                title,
                intro,
                Some(&index.id),
                Some(&commit_id),
                submitted_by,
                "live",
                None,
                SCOPE_ORG_PUBLIC,
            )?;
            self.set_showroom_pins(&rec.id, &commit_id, &pins)?;
            Ok(rec)
        })();
        match attempt {
            Ok(rec) => {
                self.conn.execute_batch("COMMIT").map_err(db_err)?;
                Ok(rec)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    // ---------- trash (soft delete, prototype #trashView) ----------
    // Deleting is an overlay: the object row stays in its own table
    // and a trash_items row hides it from the normal lists, so a
    // restore is just dropping the overlay row ("原版本与语言绑定
    // 原样保留"). Purge is the only destructive step and cascades
    // per kind. Fragment files are content-addressed and shared, so
    // purge never touches the file store.

    /// Move an object to the trash. Idempotent: re-deleting an
    /// already-trashed object returns the existing row.
    // ---------- submissions (local-first P3, design §6.3) ----------
    //
    // The server-side staging zone of the submission chain. Rows
    // here are *not* landed content: the package files sit in
    // `<root>/staging/<id>/`, outside the content-addressed store,
    // and no units / indexes / versions / showroom rows exist for
    // a pending submission — which is what makes pending content
    // structurally invisible to every distribution and material
    // face (they all read only the landed tables). Approval runs
    // `land_submission`; rejection only stamps the row.

    const SUBMISSION_COLS: &str = "id, title, intro, submitter_id, submitter_name, state, note, review_note, reviewed_by, reviewed_ms, created_ms, supersedes, source_index_id, landed_index_id, landed_showroom_id, entry_count, page_count, land_error, folder_id, scope, folder_name";

    fn row_to_submission(r: &rusqlite::Row) -> rusqlite::Result<SubmissionRec> {
        Ok(SubmissionRec {
            id: r.get(0)?,
            title: r.get(1)?,
            intro: r.get(2)?,
            submitter_id: r.get(3)?,
            submitter_name: r.get(4)?,
            state: r.get(5)?,
            note: r.get(6)?,
            review_note: r.get(7)?,
            reviewed_by: r.get(8)?,
            reviewed_ms: r.get(9)?,
            created_ms: r.get(10)?,
            supersedes: r.get(11)?,
            source_index_id: r.get(12)?,
            landed_index_id: r.get(13)?,
            landed_showroom_id: r.get(14)?,
            entry_count: r.get(15)?,
            page_count: r.get(16)?,
            land_error: r.get(17)?,
            folder_id: r.get(18)?,
            scope: r.get(19)?,
            folder_name: r.get(20)?,
        })
    }

    pub fn insert_submission(
        &self,
        rec: &SubmissionRec,
        manifest_json: &str,
    ) -> SResult<SubmissionRec> {
        self.conn
            .execute(
                "INSERT INTO submissions(id, title, intro, submitter_id, submitter_name, state, note, review_note, reviewed_by, reviewed_ms, created_ms, supersedes, source_index_id, landed_index_id, landed_showroom_id, entry_count, page_count, land_error, folder_id, scope, manifest_json, folder_name) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)",
                params![
                    rec.id,
                    rec.title,
                    rec.intro,
                    rec.submitter_id,
                    rec.submitter_name,
                    rec.state,
                    rec.note,
                    rec.review_note,
                    rec.reviewed_by,
                    rec.reviewed_ms,
                    rec.created_ms,
                    rec.supersedes,
                    rec.source_index_id,
                    rec.landed_index_id,
                    rec.landed_showroom_id,
                    rec.entry_count,
                    rec.page_count,
                    rec.land_error,
                    rec.folder_id,
                    rec.scope,
                    manifest_json,
                    rec.folder_name
                ],
            )
            .map_err(db_err)?;
        self.get_submission(&rec.id)?
            .ok_or_else(|| "提交写入后无法读回".to_string())
    }

    pub fn get_submission(&self, id: &str) -> SResult<Option<SubmissionRec>> {
        self.conn
            .query_row(
                &format!(
                    "SELECT {} FROM submissions WHERE id=?1",
                    Self::SUBMISSION_COLS
                ),
                params![id],
                Self::row_to_submission,
            )
            .optional()
            .map_err(db_err)
    }

    pub fn list_submissions(&self, state: Option<&str>) -> SResult<Vec<SubmissionRec>> {
        let sql = match state {
            Some(_) => format!(
                "SELECT {} FROM submissions WHERE state=?1 ORDER BY created_ms DESC",
                Self::SUBMISSION_COLS
            ),
            None => format!(
                "SELECT {} FROM submissions ORDER BY created_ms DESC",
                Self::SUBMISSION_COLS
            ),
        };
        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = match state {
            Some(s) => stmt
                .query_map(params![s], Self::row_to_submission)
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>(),
            None => stmt
                .query_map([], Self::row_to_submission)
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>(),
        };
        rows.map_err(db_err)
    }

    pub fn list_submissions_by_submitter(
        &self,
        user_id: &str,
    ) -> SResult<Vec<SubmissionRec>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {} FROM submissions WHERE submitter_id=?1 ORDER BY created_ms DESC",
                Self::SUBMISSION_COLS
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![user_id], Self::row_to_submission)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// The stored package manifest JSON for one submission (kept
    /// out of SubmissionRec so list responses stay small).
    pub fn submission_manifest(&self, id: &str) -> SResult<String> {
        self.conn
            .query_row(
                "SELECT manifest_json FROM submissions WHERE id=?1",
                params![id],
                |r| r.get(0),
            )
            .map_err(db_err)
    }

    pub fn set_submission_rejected(&self, id: &str, note: &str, by: &str) -> SResult<()> {
        // State-machine guard (audit M5 / chain F4): only a
        // pending submission can be rejected — a stale or
        // double-fired review must not rewrite a landed/rejected
        // row's decision record. (Merge note: the G5 wording is
        // authoritative for this function per the chain line's
        // junction note; the state guard itself is identical in
        // both lines.) Two-gate chain: rejection may land from
        // EITHER pending state — the department gate and the
        // admin gate both end the chain this way.
        let n = self
            .conn
            .execute(
                "UPDATE submissions SET state='rejected', review_note=?2, reviewed_by=?3, reviewed_ms=?4, land_error='' WHERE id=?1 AND state IN ('pending_dept','pending_admin')",
                params![id, note, by, now_ms()],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("该提交已处理，不能重复审批".into());
        }
        Ok(())
    }

    /// Record why a landing attempt rolled back. The submission
    /// itself stays pending; only the error note changes.
    pub fn set_submission_land_error(&self, id: &str, err: &str) -> SResult<()> {
        let n = self
            .conn
            .execute(
                "UPDATE submissions SET land_error=?2 WHERE id=?1",
                params![id, err],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("提交不存在".into());
        }
        Ok(())
    }

    // ---------- two-gate review chain (relay-model DESIGN §2.3/§2.4) ----------
    //
    // Both review channels (showroom rows, submission
    // packages) share one chain shape: a department gate
    // staffed by the submitter's department heads, then —
    // for scopes that reach beyond the department — an
    // admin publish gate staffed by super admins. The chain
    // position is carried in the row's state word
    // (pending_dept / pending_admin); the helpers below are
    // the only places that compute or move it.

    /// The state a fresh application enters with, given its
    /// scope and its submitter. The department gate is
    /// skipped — the application goes straight to the admin
    /// queue — when the scope keeps the historical single
    /// gate (legacy tier), when the submitter is themselves
    /// a department head or a super admin (PLAN §5: a head's
    /// own application is reviewed by an admin, never by a
    /// peer head), or when the submitter belongs to no
    /// department (no department exists that could staff
    /// the gate).
    pub fn review_initial_state(
        &self,
        scope: &str,
        submitter: &UserRec,
    ) -> SResult<String> {
        if scope_review_tier(scope) == "legacy" || submitter.role != "member" {
            return Ok("pending_admin".to_string());
        }
        if self.user_dept_ids(&submitter.id)?.is_empty() {
            return Ok("pending_admin".to_string());
        }
        Ok("pending_dept".to_string())
    }

    /// May `actor` staff the department gate for an
    /// application by `submitter_id`? Exactly: a department
    /// head whose department subtree covers at least one of
    /// the submitter's departments — the same subtree
    /// anchoring the personnel faces use. Never the
    /// submitter themselves; super admins are not staffed
    /// here (their gate is the admin gate — the review
    /// endpoints additionally let a super act at the
    /// department gate as an operational fallback, recorded
    /// under their own identity).
    pub fn can_review_dept_gate(
        &self,
        actor: &UserRec,
        submitter_id: &str,
    ) -> SResult<bool> {
        if actor.role != "dept_admin" || actor.id == submitter_id {
            return Ok(false);
        }
        let mine = self.user_dept_ids(&actor.id)?;
        let theirs = self.user_dept_ids(submitter_id)?;
        for r in &mine {
            for s in &theirs {
                if self.dept_within(s, r)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Gate one passed for a submission whose scope travels
    /// on to the admin gate: pending_dept → pending_admin.
    /// Guarded like every chain transition — a stale or
    /// double-fired approval matches no row and errors
    /// instead of moving a decided submission back into a
    /// queue.
    pub fn advance_submission_dept_gate(&self, id: &str) -> SResult<()> {
        let n = self
            .conn
            .execute(
                "UPDATE submissions SET state='pending_admin' WHERE id=?1 AND state='pending_dept'",
                params![id],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("该提交不在部门审核环节，不能通过部门审核".into());
        }
        Ok(())
    }

    /// The showroom twin of `advance_submission_dept_gate`.
    pub fn advance_showroom_dept_gate(&self, id: &str) -> SResult<()> {
        let n = self
            .conn
            .execute(
                "UPDATE showroom SET state='pending_admin' WHERE id=?1 AND state='pending_dept'",
                params![id],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("该演示不在部门审核环节，不能通过部门审核".into());
        }
        Ok(())
    }

    /// Append one review-trail row (DESIGN §2.4). Events are
    /// write-once: no update or delete path exists.
    pub fn insert_review_event(&self, ev: &ReviewEvent) -> SResult<()> {
        self.conn
            .execute(
                "INSERT INTO review_events(id, subject_kind, subject_id, gate, actor_id, actor_name, decision, note, scope, versions_json, at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![
                    ev.id,
                    ev.subject_kind,
                    ev.subject_id,
                    ev.gate,
                    ev.actor_id,
                    ev.actor_name,
                    ev.decision,
                    ev.note,
                    ev.scope,
                    ev.versions_json,
                    ev.at_ms
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// One subject's full review trail, oldest first — the
    /// order the decisions actually happened in.
    pub fn list_review_events(
        &self,
        subject_kind: &str,
        subject_id: &str,
    ) -> SResult<Vec<ReviewEvent>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, subject_kind, subject_id, gate, actor_id, actor_name, decision, note, scope, versions_json, at_ms FROM review_events WHERE subject_kind=?1 AND subject_id=?2 ORDER BY at_ms, rowid",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![subject_kind, subject_id], |r| {
                Ok(ReviewEvent {
                    id: r.get(0)?,
                    subject_kind: r.get(1)?,
                    subject_id: r.get(2)?,
                    gate: r.get(3)?,
                    actor_id: r.get(4)?,
                    actor_name: r.get(5)?,
                    decision: r.get(6)?,
                    note: r.get(7)?,
                    scope: r.get(8)?,
                    versions_json: r.get(9)?,
                    at_ms: r.get(10)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// The subject ids of one kind that carry at least one
    /// review event by this actor — the department head's
    /// "handled by me" record set, which the single-slot
    /// stamp cannot express once two gates write the same
    /// row.
    pub fn decided_subject_ids(
        &self,
        actor_id: &str,
        subject_kind: &str,
    ) -> SResult<std::collections::HashSet<String>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT DISTINCT subject_id FROM review_events WHERE actor_id=?1 AND subject_kind=?2",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![actor_id, subject_kind], |r| {
                r.get::<_, String>(0)
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows.into_iter().collect())
    }

    /// Delete a submission row and its staged package. Landed
    /// content (if any) is a separate object by then and is not
    /// touched — this removes the submission record only.
    ///
    /// A LANDED row is never deleted (F2): the row itself is the
    /// lineage mapping `landed_source_target` reads, so removing
    /// one breaks the mapping — and removing only the newest
    /// landed row silently re-points the mapping at an older
    /// landed index, forking the source's lineage into two index /
    /// entry lines. The server handler refuses the same way.
    pub fn delete_submission(&self, id: &str) -> SResult<()> {
        if let Some(rec) = self.get_submission(id)? {
            if rec.state == "landed" {
                return Err("已落地的提交记录是落地谱系凭证，不能删除".into());
            }
        }
        self.conn
            .execute("DELETE FROM submissions WHERE id=?1", params![id])
            .map_err(db_err)?;
        self.clear_submission_staging(id);
        Ok(())
    }

    /// The staging directory of one submission package:
    /// `<root>/staging/<id>/`, deliberately outside `files/` (the
    /// landed CAS) so staged bytes are unreachable through every
    /// content-addressed read path.
    ///
    /// The id segment is sanitized (audit H1): submission ids are
    /// server-minted, but this is a destructive-path API
    /// (`clear_submission_staging` runs `remove_dir_all` on the
    /// result), so the data layer never lets a caller-supplied
    /// id become a path traversal. A plain id (the only shape
    /// the system mints) maps to itself; anything containing a
    /// separator, a dot segment or a NUL maps to a hash-derived
    /// name inside the same staging root — consistent across
    /// stage / get / clear, and never outside it.
    pub fn submission_staging_dir(&self, id: &str) -> PathBuf {
        let plain = !id.is_empty()
            && id != "."
            && id != ".."
            && !id.contains('/')
            && !id.contains('\\')
            && !id.contains('\0');
        let name = if plain {
            id.to_string()
        } else {
            let mut h = Sha256::new();
            h.update(id.as_bytes());
            format!("invalid-{:x}", h.finalize())
        };
        self.root.join("staging").join(name)
    }

    /// Store one package file in the staging zone, verifying the
    /// bytes against the manifest's claimed SHA-256 (the same
    /// hash the landed CAS will key on after landing).
    pub fn stage_submission_file(&self, id: &str, hash: &str, bytes: &[u8]) -> SResult<()> {
        let mut h = Sha256::new();
        h.update(bytes);
        let actual = format!("{:x}", h.finalize());
        if actual != hash {
            return Err(format!(
                "提交包文件哈希不符（清单 {hash}，实际 {actual}）"
            ));
        }
        let sub = if hash.len() >= 2 { &hash[..2] } else { "00" };
        let dir = self.submission_staging_dir(id).join("files").join(sub);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{hash}.bin"));
        if !path.exists() {
            craft_atomic::atomic_write(&path, bytes).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn staged_file_get(&self, id: &str, hash: &str) -> SResult<Vec<u8>> {
        // The hash comes from the client-supplied manifest
        // (audit M1): it must have exactly the stored-digest
        // shape before it may become a path, and the bytes read
        // back are re-verified against it. Without this, a
        // crafted fragment_hash could walk out of the staging
        // zone into the landed CAS and land content the package
        // never uploaded.
        if !is_sha256_hex(hash) {
            return Err(format!("待审包文件哈希不合法: {hash}"));
        }
        let path = self
            .submission_staging_dir(id)
            .join("files")
            .join(&hash[..2])
            .join(format!("{hash}.bin"));
        let bytes = std::fs::read(&path).map_err(|e| format!("待审包文件 {hash}: {e}"))?;
        let mut h = Sha256::new();
        h.update(&bytes);
        let actual = format!("{:x}", h.finalize());
        if actual != hash {
            return Err(format!(
                "待审包文件 {hash} 哈希复验不符（实际 {actual}）"
            ));
        }
        Ok(bytes)
    }

    pub fn clear_submission_staging(&self, id: &str) {
        let _ = std::fs::remove_dir_all(self.submission_staging_dir(id));
    }

    /// Bytes one submission's staged package occupies on disk
    /// (0 once its staging has been cleared).
    pub fn submission_staged_bytes(&self, id: &str) -> u64 {
        dir_tree_bytes(&self.submission_staging_dir(id))
    }

    /// The settings key holding the pending-submission retention
    /// window, in days (server settings table; written only
    /// through the super-gated settings endpoint).
    pub const SUBMISSION_TTL_KEY: &'static str = "submission_pending_ttl_days";

    /// Retention default (user ruling 2026-11-25, item 11): a
    /// pending submission's staged package is kept 30 days.
    pub const SUBMISSION_TTL_DEFAULT_DAYS: i64 = 30;

    /// The effective retention window in days. A stored value of
    /// 0 (or negative) means "never expire" — an explicit escape
    /// hatch a super admin can set; a missing or unparsable value
    /// falls back to the ruled default rather than failing.
    pub fn submission_pending_ttl_days(&self) -> SResult<i64> {
        match self.get_setting(Self::SUBMISSION_TTL_KEY)? {
            Some(v) => Ok(v
                .trim()
                .parse::<i64>()
                .unwrap_or(Self::SUBMISSION_TTL_DEFAULT_DAYS)),
            None => Ok(Self::SUBMISSION_TTL_DEFAULT_DAYS),
        }
    }

    /// Expire every pending submission older than the retention
    /// window: its staged package is deleted and the row moves
    /// to the terminal `expired` state (the record itself is
    /// kept — it stays visible in the submitter's 「我的提交」
    /// and in the review records, with the expiry explanation in
    /// review_note). Returns the ids that actually transitioned.
    ///
    /// Concurrency: the state flip is a guarded UPDATE
    /// (`... WHERE state='pending'`, the set_submission_rejected
    /// pattern) and the staging directory is removed only when
    /// this call won that flip. Landing re-checks the state
    /// inside its BEGIN IMMEDIATE transaction, so a submission
    /// being landed concurrently either commits first (the
    /// UPDATE then matches 0 rows — nothing is expired and no
    /// file is touched) or observes `expired` on its in-flight
    /// re-check and rolls back before reading any staged byte.
    /// A submission can therefore never lose its files mid-land.
    pub fn sweep_expired_submissions(&self, now: i64) -> SResult<Vec<String>> {
        let days = self.submission_pending_ttl_days()?;
        if days <= 0 {
            return Ok(Vec::new());
        }
        let cutoff = now - days * 86_400_000;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, submitter_id, title FROM submissions WHERE state IN ('pending_dept','pending_admin') AND created_ms<?1 ORDER BY created_ms",
            )
            .map_err(db_err)?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map(params![cutoff], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?;
        drop(stmt);
        let note = format!(
            "待审超过保留天数（{days} 天），暂存已自动清理，请重新提交"
        );
        let mut expired = Vec::new();
        for (id, submitter_id, title) in &rows {
            let n = self
                .conn
                .execute(
                    "UPDATE submissions SET state='expired', review_note=?2, reviewed_by='', reviewed_ms=?3, land_error='' WHERE id=?1 AND state IN ('pending_dept','pending_admin')",
                    params![id.as_str(), note, now],
                )
                .map_err(db_err)?;
            if n == 1 {
                self.clear_submission_staging(id);
                // Message center (full version): the submitter
                // learns of the expiry from the notification
                // stream, not only by re-checking 我的提交. The
                // flip already committed above; a failed message
                // write must never fail the sweep, so the result
                // is deliberately dropped.
                let _ = self.notify_user(
                    submitter_id,
                    "expired",
                    "投稿已过期",
                    &format!("《{title}》{note}"),
                    "submission",
                    id,
                );
                expired.push(id.clone());
            }
        }
        Ok(expired)
    }

    /// Grace window for the orphan staging sweep, in
    /// milliseconds: a staging directory whose newest content
    /// is younger than this is never touched. The stage →
    /// insert window of a live create-submission request is a
    /// single HTTP request (seconds even for a large package:
    /// the bytes are staged to local disk as they arrive), and
    /// an upload in flight keeps producing fresh mtimes, so
    /// 24h clears that window by orders of magnitude while
    /// still draining crash debris a day after it lands —
    /// far inside the 30-day pending retention window. The
    /// grace is deliberately independent of
    /// `SUBMISSION_TTL_KEY`: the TTL's "never expire" escape
    /// hatch governs *pending submissions* (rows with a
    /// submitter and a record), not row-less crash debris,
    /// which has no owner to protect.
    pub const SUBMISSION_STAGING_ORPHAN_GRACE_MS: i64 = 86_400_000;

    /// Sweep orphaned submission staging directories
    /// (data-consistency audit F10, 2026-12-04).
    ///
    /// Every row-driven cleanup (`delete_submission`, the
    /// land/reject handler clears, `sweep_expired_submissions`)
    /// can only see staging whose submission row exists. Two
    /// debris classes fall outside that net:
    ///
    /// * **Row-less directories** — the create-submission
    ///   handler stages the package bytes *before* the row
    ///   insert (the insert is the commit point); a process
    ///   crash, kill or power loss inside that window — or a
    ///   failed best-effort clear on the error path — leaves
    ///   a directory whose row never existed.
    /// * **Terminal-row directories** — landing, rejection
    ///   and expiry all flip the row first and clear staging
    ///   afterwards; a crash between the flip and the clear
    ///   (or a silently failed `remove_dir_all`, whose
    ///   result `clear_submission_staging` drops) leaves the
    ///   package behind a `landed` / `rejected` / `expired`
    ///   row that no path ever looks at again.
    ///
    /// A directory is removed only when it is provably dead:
    /// it maps to no row, or to a row in a terminal state,
    /// AND its newest content (the latest mtime anywhere in
    /// the tree) is older than
    /// `SUBMISSION_STAGING_ORPHAN_GRACE_MS`. A `pending`
    /// row's directory is live by definition (awaiting
    /// review is the normal state, up to the TTL) and is
    /// never touched; a directory in an unrecognized state,
    /// a non-directory entry, a symlink, or a tree that
    /// cannot be fully stat'ed is kept — uncertainty always
    /// resolves to "keep". Multi-instance safe: another
    /// process mid-upload keeps its directory's mtimes
    /// fresh, so the grace window is also the cross-process
    /// guard.
    ///
    /// Best-effort by contract: per-directory failures are
    /// logged and skipped, removals are logged, and the
    /// caller never fails. Returns the names of the
    /// directories actually removed.
    pub fn sweep_orphan_submission_staging(&self, now: i64) -> Vec<String> {
        let staging_root = self.root.join("staging");
        // Claimed set: directory name → row state, for every
        // submission row that exists. The name goes through
        // the same sanitizing mapping as every staging path,
        // so plain ids claim themselves and hashed
        // `invalid-…` names claim their hash name.
        let mut claimed: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        {
            let prepared = self
                .conn
                .prepare("SELECT id, state FROM submissions");
            match prepared {
                Ok(mut stmt) => {
                    let rows = stmt.query_map([], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    });
                    match rows {
                        Ok(mapped) => {
                            for row in mapped {
                                match row {
                                    Ok((id, state)) => {
                                        if let Some(name) = self
                                            .submission_staging_dir(&id)
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                        {
                                            claimed.insert(name.to_string(), state);
                                        }
                                    }
                                    Err(e) => {
                                        eprintln!(
                                            "submission staging orphan sweep skipped: {e}"
                                        );
                                        return Vec::new();
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            eprintln!(
                                "submission staging orphan sweep skipped: {e}"
                            );
                            return Vec::new();
                        }
                    }
                }
                Err(e) => {
                    eprintln!("submission staging orphan sweep skipped: {e}");
                    return Vec::new();
                }
            }
        }
        let entries = match std::fs::read_dir(&staging_root) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Vec::new();
            }
            Err(e) => {
                eprintln!("submission staging orphan sweep skipped: {e}");
                return Vec::new();
            }
        };
        let mut removed: Vec<String> = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };
            // Only real directories are staging packages.
            // Files and symlinks in the root were not made by
            // any staging path — keep them, untouched.
            match entry.file_type() {
                Ok(t) if t.is_dir() => {}
                _ => continue,
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let reason = match claimed.get(&name) {
                None => "no submission row",
                Some(state) if review_is_pending(state) => continue,
                Some(state)
                    if state == "landed"
                        || state == "rejected"
                        || state == "expired" =>
                {
                    "submission already terminal"
                }
                // A state this build does not know: the row
                // may still have a live reader in a newer
                // build. Keep.
                Some(_) => continue,
            };
            let latest = match dir_tree_latest_mtime_ms(&entry.path()) {
                Some(ms) => ms,
                // A tree that cannot be fully read may be a
                // package mid-write behind a locked file —
                // uncertainty keeps.
                None => continue,
            };
            if now - latest < Self::SUBMISSION_STAGING_ORPHAN_GRACE_MS {
                continue;
            }
            match std::fs::remove_dir_all(entry.path()) {
                Ok(()) => {
                    eprintln!(
                        "submission staging orphan swept: {name} ({reason})"
                    );
                    removed.push(name);
                }
                Err(e) => {
                    eprintln!(
                        "submission staging orphan sweep: cannot remove {name}: {e}"
                    );
                }
            }
        }
        removed
    }
}

/// The newest mtime (ms since epoch) anywhere in a directory
/// tree — the tree's last-activity timestamp. `None` when any
/// entry cannot be stat'ed or listed: callers treat an
/// unreadable tree as live rather than guessing. A timestamp
/// before the epoch collapses to 0 (as old as it gets).
fn dir_tree_latest_mtime_ms(path: &std::path::Path) -> Option<i64> {
    fn mtime_ms(md: &std::fs::Metadata) -> Option<i64> {
        let t = md.modified().ok()?;
        Some(
            t.duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0),
        )
    }
    let mut latest = mtime_ms(&std::fs::metadata(path).ok()?)?;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).ok()? {
            let entry = entry.ok()?;
            let md = entry.metadata().ok()?;
            latest = latest.max(mtime_ms(&md)?);
            if md.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    Some(latest)
}
