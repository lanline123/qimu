//! Notification storage (message center), split out of
//! `store.rs` along its section banners (structure audit
//! 2026-12-01). Every item is an `impl Store` block; the move
//! is byte-equivalent and no call site changes.

use crate::auth::{new_id, now_ms};
use crate::store::*;
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

impl Store {
    // ---------------- notifications (message center, full
    // version — user ruling 2026-11-25) ----------------
    //
    // One table, two stores (see NotificationRec): the server
    // writes rows at workflow transition points and serves them
    // through GET /v1/notifications; a client library mirrors
    // those rows (same ids) next to its own local `system` rows
    // and owns the read flags and the deletion tombstones.

    /// Write one server-side notification row. Callers at
    /// transition points deliberately drop the Result: a failed
    /// message write must never roll back the workflow action
    /// that produced it.
    pub fn notify_user(
        &self,
        user_id: &str,
        kind: &str,
        title: &str,
        body: &str,
        ref_kind: &str,
        ref_id: &str,
    ) -> SResult<String> {
        if user_id.is_empty() {
            return Err("通知缺少接收人".into());
        }
        let id = new_id("ntf");
        self.conn
            .execute(
                "INSERT INTO notifications(id, user_id, kind, title, body, ref_kind, ref_id, created_ms, read, source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,0,'server')",
                params![id, user_id, kind, title, body, ref_kind, ref_id, now_ms()],
            )
            .map_err(db_err)?;
        Ok(id)
    }

    /// Every enabled super-admin's user id — the reviewer set
    /// that "有新待审批" notifications fan out to (submission and
    /// showroom review are both super-gated).
    pub fn super_user_ids(&self) -> SResult<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM users WHERE role='super' AND disabled=0 ORDER BY rowid")
            .map_err(db_err)?;
        let ids = stmt
            .query_map([], |r| r.get(0))
            .map_err(db_err)?
            .collect::<Result<Vec<String>, _>>()
            .map_err(db_err)?;
        Ok(ids)
    }

    /// Fan one notification out to every super admin. Fully
    /// best-effort: per-recipient failures are swallowed here so
    /// a caller at a transition point has nothing to handle.
    pub fn notify_supers(
        &self,
        kind: &str,
        title: &str,
        body: &str,
        ref_kind: &str,
        ref_id: &str,
    ) {
        if let Ok(ids) = self.super_user_ids() {
            for uid in ids {
                let _ = self.notify_user(&uid, kind, title, body, ref_kind, ref_id);
            }
        }
    }

    /// Fan one notification out to the department gate's
    /// reviewer set for a submission by `submitter_id`:
    /// every enabled department head whose subtree covers
    /// the submitter (the `can_review_dept_gate` set — the
    /// submitter themselves never included). The department
    /// gate's twin of `notify_supers`, with the same
    /// best-effort contract.
    pub fn notify_dept_reviewers(
        &self,
        submitter_id: &str,
        kind: &str,
        title: &str,
        body: &str,
        ref_kind: &str,
        ref_id: &str,
    ) {
        let Ok(users) = self.list_users() else {
            return;
        };
        for u in users.iter().filter(|u| !u.disabled) {
            if self.can_review_dept_gate(u, submitter_id).unwrap_or(false) {
                let _ = self.notify_user(&u.id, kind, title, body, ref_kind, ref_id);
            }
        }
    }

    /// The server pull face: one user's notifications, newest
    /// first. `since_ms` is an incremental cursor (strictly
    /// greater); clients merge by id, so an overlapping window
    /// is harmless.
    pub fn list_notifications(
        &self,
        user_id: &str,
        since_ms: i64,
    ) -> SResult<Vec<NotificationRec>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, user_id, kind, title, body, ref_kind, ref_id, created_ms, read, source, rowid FROM notifications WHERE user_id=?1 AND created_ms>?2 ORDER BY created_ms DESC, rowid DESC LIMIT 500",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![user_id, since_ms], |r| {
                Ok(NotificationRec {
                    id: r.get(0)?,
                    user_id: r.get(1)?,
                    kind: r.get(2)?,
                    title: r.get(3)?,
                    body: r.get(4)?,
                    ref_kind: r.get(5)?,
                    ref_id: r.get(6)?,
                    created_ms: r.get(7)?,
                    read: r.get(8)?,
                    source: r.get(9)?,
                    seq: r.get(10)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// The instant channel's read (tail D): rows strictly
    /// after the client's seq cursor, oldest first so a
    /// burst lands in order. The wait handler re-asks
    /// this until a row stands or its window closes.
    pub fn list_notifications_after_seq(
        &self,
        user_id: &str,
        since_seq: i64,
    ) -> SResult<Vec<NotificationRec>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, user_id, kind, title, body, ref_kind, ref_id, created_ms, read, source, rowid FROM notifications WHERE user_id=?1 AND rowid>?2 ORDER BY rowid ASC LIMIT 500",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![user_id, since_seq], |r| {
                Ok(NotificationRec {
                    id: r.get(0)?,
                    user_id: r.get(1)?,
                    kind: r.get(2)?,
                    title: r.get(3)?,
                    body: r.get(4)?,
                    ref_kind: r.get(5)?,
                    ref_id: r.get(6)?,
                    created_ms: r.get(7)?,
                    read: r.get(8)?,
                    source: r.get(9)?,
                    seq: r.get(10)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Record one of this machine's own operation-feedback
    /// messages in the local library (kind `system`). `user_id`
    /// is the signed-in user at the time, or "" — the local list
    /// face shows local rows regardless (they are this machine's
    /// feedback, not an account's data).
    pub fn insert_local_system_message(
        &self,
        title: &str,
        body: &str,
        user_id: &str,
    ) -> SResult<NotificationRec> {
        self.insert_local_message("system", title, body, "", "", user_id)
    }

    /// The general local-message writer behind
    /// `insert_local_system_message`: a caller-chosen `kind`
    /// plus an optional jump reference (`ref_kind` / `ref_id`,
    /// empty for none) — the form the paste-dedup duplicate
    /// notices ride (kind `duplicate`, ref to the page entity).
    /// Local rows are this machine's own feedback: they land
    /// in the local library with source 'local' and show
    /// regardless of sign-in, exactly like system rows.
    pub fn insert_local_message(
        &self,
        kind: &str,
        title: &str,
        body: &str,
        ref_kind: &str,
        ref_id: &str,
        user_id: &str,
    ) -> SResult<NotificationRec> {
        // Dedup (fix-forward audit): a repeated important
        // message — the same failure retried, the same page
        // pasted again — must not stack a fresh unread row
        // per attempt. An unread local row with the same
        // kind, title and reference already says it; bump
        // its time so it stands at the top again and return
        // it instead of inserting. Once the user reads it,
        // the next occurrence inserts anew. The reference
        // rides in the key so same-titled notices about
        // different objects (duplicate-page cards) stay
        // distinct rows.
        if !title.is_empty() {
            let existing: Option<NotificationRec> = self
                .conn
                .query_row(
                    "SELECT id, user_id, kind, title, body, ref_kind, ref_id, created_ms, read, source FROM notifications WHERE source='local' AND read=0 AND kind=?1 AND title=?2 AND ref_kind=?3 AND ref_id=?4 ORDER BY created_ms DESC, rowid DESC LIMIT 1",
                    params![kind, title, ref_kind, ref_id],
                    |r| {
                        Ok(NotificationRec {
                            id: r.get(0)?,
                            user_id: r.get(1)?,
                            kind: r.get(2)?,
                            title: r.get(3)?,
                            body: r.get(4)?,
                            ref_kind: r.get(5)?,
                            ref_id: r.get(6)?,
                            created_ms: r.get(7)?,
                            read: r.get(8)?,
                            source: r.get(9)?,
                            seq: 0,
                        })
                    },
                )
                .optional()
                .map_err(db_err)?;
            if let Some(mut rec) = existing {
                rec.created_ms = now_ms();
                self.conn
                    .execute(
                        "UPDATE notifications SET created_ms=?2 WHERE id=?1",
                        params![rec.id, rec.created_ms],
                    )
                    .map_err(db_err)?;
                return Ok(rec);
            }
        }
        let rec = NotificationRec {
            id: new_id("loc"),
            user_id: user_id.to_string(),
            kind: kind.to_string(),
            title: title.to_string(),
            body: body.to_string(),
            ref_kind: ref_kind.to_string(),
            ref_id: ref_id.to_string(),
            created_ms: now_ms(),
            read: 0,
            source: "local".into(),
            seq: 0,
        };
        self.conn
            .execute(
                "INSERT INTO notifications(id, user_id, kind, title, body, ref_kind, ref_id, created_ms, read, source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,0,'local')",
                params![
                    rec.id,
                    rec.user_id,
                    rec.kind,
                    rec.title,
                    rec.body,
                    rec.ref_kind,
                    rec.ref_id,
                    rec.created_ms
                ],
            )
            .map_err(db_err)?;
        Ok(rec)
    }

    /// Merge pulled server rows into the local mirror. Rules:
    /// a tombstoned id is skipped (locally deleted — never
    /// resurrects, ruling C2); an id already present is left
    /// untouched, so its local read flag survives; a new id
    /// lands unread with source='server'. Returns how many rows
    /// were actually inserted.
    pub fn merge_server_notifications(
        &self,
        items: &[NotificationRec],
    ) -> SResult<usize> {
        let mut inserted = 0usize;
        for it in items {
            let tombstoned: bool = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM notification_tombstones WHERE server_id=?1",
                    params![it.id],
                    |r| r.get::<_, i64>(0),
                )
                .map_err(db_err)?
                > 0;
            if tombstoned {
                continue;
            }
            let n = self
                .conn
                .execute(
                    "INSERT OR IGNORE INTO notifications(id, user_id, kind, title, body, ref_kind, ref_id, created_ms, read, source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,0,'server')",
                    params![
                        it.id,
                        it.user_id,
                        it.kind,
                        it.title,
                        it.body,
                        it.ref_kind,
                        it.ref_id,
                        it.created_ms
                    ],
                )
                .map_err(db_err)?;
            inserted += n;
        }
        Ok(inserted)
    }

    /// The local list face: this machine's own rows plus the
    /// signed-in user's mirrored server rows, newest first.
    /// Logged out (user_id ""), only local rows show — server
    /// rows wait for their owner.
    pub fn list_local_messages(&self, user_id: &str) -> SResult<Vec<NotificationRec>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, user_id, kind, title, body, ref_kind, ref_id, created_ms, read, source FROM notifications WHERE source='local' OR user_id=?1 ORDER BY created_ms DESC, rowid DESC LIMIT 500",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![user_id], |r| {
                Ok(NotificationRec {
                    id: r.get(0)?,
                    user_id: r.get(1)?,
                    kind: r.get(2)?,
                    title: r.get(3)?,
                    body: r.get(4)?,
                    ref_kind: r.get(5)?,
                    ref_id: r.get(6)?,
                    created_ms: r.get(7)?,
                    read: r.get(8)?,
                    source: r.get(9)?,
                    seq: 0,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Unread count over the same visible set as
    /// `list_local_messages` — the toolbar bell's real number.
    pub fn count_local_unread(&self, user_id: &str) -> SResult<i64> {
        let n = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM notifications WHERE read=0 AND (source='local' OR user_id=?1)",
                params![user_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(n)
    }

    /// Mark one local message read (the per-card click). A
    /// missing id is a no-op, not an error — the list may have
    /// been cleared between render and click.
    pub fn mark_local_message_read(&self, id: &str) -> SResult<()> {
        self.conn
            .execute(
                "UPDATE notifications SET read=1 WHERE id=?1",
                params![id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    fn tombstone_server_message(&self, server_id: &str) -> SResult<()> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO notification_tombstones(server_id, deleted_ms) VALUES(?1,?2)",
                params![server_id, now_ms()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Delete one local message. A server-origin row also drops
    /// a tombstone, so the next pull does not resurrect it; the
    /// server's own row is never touched (ruling C2).
    pub fn delete_local_message(&self, id: &str) -> SResult<()> {
        let source: Option<String> = self
            .conn
            .query_row(
                "SELECT source FROM notifications WHERE id=?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        let Some(source) = source else {
            return Ok(());
        };
        if source == "server" {
            self.tombstone_server_message(id)?;
        }
        self.conn
            .execute("DELETE FROM notifications WHERE id=?1", params![id])
            .map_err(db_err)?;
        Ok(())
    }

    /// The clear dialog's three modes over the visible set:
    /// `mode` is "all" | "kind" | "older" (older uses
    /// `older_days`, the dialog's default 7). Read and unread
    /// alike — the condition is the only filter. Server-origin
    /// rows in the deleted set are tombstoned first. Returns the
    /// number of rows removed.
    pub fn clear_local_messages(
        &self,
        user_id: &str,
        mode: &str,
        kind: &str,
        older_days: i64,
    ) -> SResult<usize> {
        let cond = match mode {
            "all" => "",
            "kind" => " AND kind=?2",
            "older" => " AND created_ms<?2",
            _ => return Err(format!("未知的清理方式：{mode}")),
        };
        let cutoff = now_ms() - older_days.max(0) * 86_400_000;
        let select = format!(
            "SELECT id, source FROM notifications WHERE (source='local' OR user_id=?1){cond}"
        );
        let mut stmt = self.conn.prepare(&select).map_err(db_err)?;
        let map_row = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?));
        let victims: Vec<(String, String)> = match mode {
            "kind" => stmt
                .query_map(params![user_id, kind], map_row)
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?,
            "older" => stmt
                .query_map(params![user_id, cutoff], map_row)
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?,
            _ => stmt
                .query_map(params![user_id], map_row)
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?,
        };
        drop(stmt);
        for (id, source) in &victims {
            if source == "server" {
                self.tombstone_server_message(id)?;
            }
        }
        let delete = format!(
            "DELETE FROM notifications WHERE (source='local' OR user_id=?1){cond}"
        );
        let n = match mode {
            "kind" => self
                .conn
                .execute(&delete, params![user_id, kind])
                .map_err(db_err)?,
            "older" => self
                .conn
                .execute(&delete, params![user_id, cutoff])
                .map_err(db_err)?,
            _ => self
                .conn
                .execute(&delete, params![user_id])
                .map_err(db_err)?,
        };
        Ok(n)
    }

    /// (pending count, staged bytes) a submitter currently holds
    /// in the staging zone — the create-submission quota (F5)
    /// reads this. Bytes are measured on disk: the staging
    /// directories are the staged truth.
    pub fn pending_submission_usage(&self, submitter_id: &str) -> SResult<(usize, u64)> {
        let mut count = 0usize;
        let mut bytes = 0u64;
        for sub in self.list_submissions_by_submitter(submitter_id)? {
            if !review_is_pending(&sub.state) {
                continue;
            }
            count += 1;
            bytes += self.submission_staged_bytes(&sub.id);
        }
        Ok((count, bytes))
    }

    /// The landed target of a submitter's local source (line
    /// SR3-a): the module index (and showroom entry) a
    /// submitter's local index already landed as, if any. Same
    /// mapping record (the submissions rows themselves, newest
    /// landed row wins, keyed by submitter + source), but the
    /// landed index must still exist as a canonical index --
    /// a binned index reads as gone through `get_index`
    /// (user ruling 2026-12-21), so existence is the whole
    /// validity check. A pre-SR3-a
    /// landed row names a legacy index, which is not a canonical
    /// carrier: this returns None for it and the landing builds
    /// a fresh canonical index, while the entry half of the
    /// lineage (`landed_source_entry`, anchor-agnostic) still
    /// refreshes the source's one showroom entry onto it.
    pub fn landed_source_canon_target(
        &self,
        submitter_id: &str,
        source_index_id: &str,
    ) -> SResult<Option<(String, Option<String>)>> {
        let row = self
            .conn
            .query_row(
                "SELECT landed_index_id, landed_showroom_id FROM submissions WHERE submitter_id=?1 AND source_index_id=?2 AND state='landed' AND landed_index_id IS NOT NULL ORDER BY created_ms DESC, rowid DESC LIMIT 1",
                params![submitter_id, source_index_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()
            .map_err(db_err)?;
        let Some((index_id, showroom_id)) = row else {
            return Ok(None);
        };
        if crate::module_model::get_index(&self.conn, &index_id)
            .map_err(db_err)?
            .is_none()
        {
            return Ok(None);
        }
        Ok(Some((index_id, showroom_id)))
    }

    /// The showroom entry a submitter's source index most recently
    /// landed as — the entry half of the lineage mapping, read
    /// WITHOUT the index-side validity checks
    /// `landed_source_target` applies (F3). Landing uses it when
    /// the landed index itself is no longer reusable (trashed or
    /// deleted): the entry may still exist and must be refreshed
    /// onto the new landing rather than duplicated, or the source
    /// ends up owning two live entries.
    pub fn landed_source_entry(
        &self,
        submitter_id: &str,
        source_index_id: &str,
    ) -> SResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT landed_showroom_id FROM submissions WHERE submitter_id=?1 AND source_index_id=?2 AND state='landed' AND landed_showroom_id IS NOT NULL ORDER BY created_ms DESC, rowid DESC LIMIT 1",
                params![submitter_id, source_index_id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(db_err)
    }

    /// Does this submission refresh an entry already published
    /// at an org tier (`org_public` / `parent_org`)? Such an
    /// entry belongs to the admin once published (user ruling
    /// 2026-12-15, reaffirmed 2026-12-20): the original
    /// submitter re-submitting at a narrower scope must not
    /// narrow it or swap its content on a department approval
    /// alone — the package travels the admin gate as well,
    /// exactly like an org-tier scope. The review endpoint
    /// uses this to advance (not land) at the department
    /// gate; the landing itself refuses a dept-gate landing
    /// over an org entry as the backstop.
    pub fn submission_refreshes_org_entry(
        &self,
        submitter_id: &str,
        source_index_id: Option<&str>,
    ) -> SResult<bool> {
        let Some(src) = source_index_id.filter(|s| !s.is_empty()) else {
            return Ok(false);
        };
        let Some(entry_id) = self.landed_source_entry(submitter_id, src)? else {
            return Ok(false);
        };
        Ok(self
            .get_showroom_any(&entry_id)?
            .is_some_and(|e| scope_review_tier(&e.scope) == "org"))
    }

    /// One showroom row by id, WITHOUT the trash overlay filter
    /// `get_showroom` applies (F3): landing needs the row even
    /// while it is trashed, so it can refresh (and un-trash) the
    /// single entry a source owns instead of inserting a second
    /// one that would collide with it on restore.
    pub fn get_showroom_any(&self, id: &str) -> SResult<Option<ShowroomRec>> {
        self.conn
            .query_row(
                "SELECT id, title, intro, submitted_by, state, created_ms, scope, review_note, reviewed_by, reviewed_ms, folder_id, canon_index_id, canon_commit_id FROM showroom WHERE id=?1",
                params![id],
                |r| {
                    Ok(ShowroomRec {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        intro: r.get(2)?,
                        submitted_by: r.get(3)?,
                        state: r.get(4)?,
                        created_ms: r.get(5)?,
                        scope: r.get(6)?,
                        review_note: r.get(7)?,
                        reviewed_by: r.get(8)?,
                        reviewed_ms: r.get(9)?,
                        folder_id: r.get(10)?,
                        canon_index_id: r.get(11)?,
                        canon_commit_id: r.get(12)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)
    }

    /// The landing transaction (design §6.3): rebuild a pending
    /// submission's package as organization content and stamp
    /// the submission landed. Under the 2026-12-20 upload
    /// model this is the one upload road: a local modification
    /// arrives as a submission (reviewed for every submitter,
    /// super admins included — the gate state is decided
    /// before this seat) and lands as a NEW version of the
    /// server module its source mapping names; a same-number
    /// changed version is refused rather than edited in
    /// place, and a single-language-group package composes
    /// its new version with the current version's remaining
    /// groups carried over (both判读s at the version loop).
    /// The package is a format-2
    /// canonical manifest (line SR3-a manifest refactor) and
    /// the rebuild consumes it natively: one module per
    /// manifest module, one formal module version per manifest
    /// version (its language groups' pages landed one by one
    /// through the import kernel's fingerprint reuse), a
    /// canonical index whose
    /// entries go through the standing commit path, the index's
    /// pin board frozen as the publish pins, and a live showroom
    /// entry anchored on that index (line SR1-a). No legacy
    /// unit / rendition / version / index rows are written.
    /// All database writes run inside one SQLite transaction: any
    /// failure rolls the whole landing back, leaving the
    /// submission pending (the caller records the reason via
    /// `set_submission_land_error`) and the staged package intact.
    /// Fragment bytes move through the content-addressed store
    /// (the import kernel's per-page `file_put`); files written
    /// before a rollback stay in the CAS as unreferenced
    /// orphans, harmless by construction (content-addressed,
    /// deduplicated, never served without a page row pointing
    /// at them). Ids are re-minted server-side (design §9 R4);
    /// a Locked entry re-locks onto the landed counterpart of
    /// the version the package resolved for it. Source lineage:
    /// when the submitter's local index already landed once
    /// (see `landed_source_canon_target`), the package lands as
    /// a new commit on that same canonical index and refreshes
    /// its single showroom entry, re-anchoring it to the
    /// landing's new commit and re-freezing its pin board — so
    /// the entry's formal version only ever changes through a
    /// reviewed landing, never by following the head — instead
    /// of minting a duplicate index and entry. When the landed
    /// index is no longer reusable (deleted), the package lands
    /// on a fresh index but still refreshes the source's
    /// existing entry (see `landed_source_entry`), so a source
    /// never owns two entries.
    pub fn land_submission(
        &self,
        id: &str,
        manifest: &CanonSubmissionManifest,
        reviewer: &str,
    ) -> SResult<(String, String)> {
        self.land_submission_inner(id, manifest, reviewer, None)
    }

    /// Landing with its trail row (A3 review-record
    /// consistency): the review event is inserted inside the
    /// landing transaction itself, so the landed content, the
    /// submission's landed stamp and the audit record commit
    /// together or not at all. Before this, the endpoint
    /// landed first (committed) and inserted the event
    /// afterwards — a crash or insert failure in between left
    /// published content with no approval record, and the
    /// already-landed row refused any retry. The review
    /// endpoint uses this; the bare `land_submission` remains
    /// for callers that record no decision.
    pub fn land_submission_with_event(
        &self,
        id: &str,
        manifest: &CanonSubmissionManifest,
        reviewer: &str,
        ev: &ReviewEvent,
    ) -> SResult<(String, String)> {
        self.land_submission_inner(id, manifest, reviewer, Some(ev))
    }

    fn land_submission_inner(
        &self,
        id: &str,
        manifest: &CanonSubmissionManifest,
        reviewer: &str,
        event: Option<&ReviewEvent>,
    ) -> SResult<(String, String)> {
        let sub = self
            .get_submission(id)?
            .ok_or_else(|| "提交不存在".to_string())?;
        if sub.state == "expired" {
            return Err(
                "该提交已过期（待审超过保留天数，暂存已清理），不能落地，请提交人重新提交"
                    .into(),
            );
        }
        if !review_is_pending(&sub.state) {
            return Err("该提交已处理，不能重复落地".into());
        }
        // Two-gate chain (relay-model DESIGN §2.3): an
        // org-tier package still sitting at the department
        // gate must never land — the admin gate does not
        // publish what the department gate has not passed
        // (no gate-skipping, enforced here in the landing
        // itself, not only in the review endpoint). A
        // dept-tier package at pending_dept lands exactly
        // here: its department gate IS its approval.
        if scope_review_tier(&sub.scope) == "org" && sub.state == "pending_dept" {
            return Err("该提交尚未通过部门审核，不能落地".into());
        }
        // Admin-owns-published backstop (user ruling
        // 2026-12-20): refreshing an entry already published
        // at an org tier — narrowing its scope or swapping
        // its content — needs the admin gate, whatever scope
        // the new package carries. A department approval
        // alone never lands over it.
        if sub.state == "pending_dept"
            && self.submission_refreshes_org_entry(
                &sub.submitter_id,
                sub.source_index_id.as_deref(),
            )?
        {
            return Err(
                "已发布到组织的演示归管理员管理，改可见范围或换内容须管理员审批，不能仅凭部门审核落地"
                    .into(),
            );
        }
        // Manifest consistency, checked before the transaction so
        // a malformed package fails fast and stays pending. The
        // manifest is format 2, canonical-native (line SR3-a
        // manifest refactor): a format-1 package still sitting in
        // staging is refused by name — staged legacy packages are
        // not migrated and not read compatibly (see the manifest
        // type's format-history note); the submitter re-submits
        // from a current client. The refusal is explicit and the
        // submission stays pending with the reason recorded by
        // the caller, never a silent drop.
        if manifest.format == 1 {
            return Err(
                "提交包为旧格式（format 1），当前版本已不受理，请提交人用当前客户端重新提交"
                    .into(),
            );
        }
        if manifest.format != 2 {
            return Err("提交包格式版本不受支持".into());
        }
        if manifest.commit.entries.is_empty() {
            return Err("提交包没有任何条目".into());
        }
        // No duplicate ids inside the manifest itself: the
        // landing maps below key on id, so a repeated module or
        // version id would mint a second object the map
        // overwrites — an empty orphan in the landing group, or
        // the same version landed twice.
        let module_ids: HashSet<&str> =
            manifest.modules.iter().map(|m| m.id.as_str()).collect();
        if module_ids.len() != manifest.modules.len() {
            return Err("提交包清单不一致：模块 id 重复".into());
        }
        let version_ids: HashSet<&str> =
            manifest.versions.iter().map(|v| v.id.as_str()).collect();
        if version_ids.len() != manifest.versions.len() {
            return Err("提交包清单不一致：版本 id 重复".into());
        }
        for v in &manifest.versions {
            if !module_ids.contains(v.module_id.as_str()) {
                return Err(format!(
                    "提交包清单不一致：版本 {} 引用了未声明的模块",
                    v.id
                ));
            }
            // A canonical version is a multi-language bundle
            // with exactly one page group per language; a
            // package version with no group, a repeated
            // language, or an empty group can never be what
            // review saw.
            if v.groups.is_empty() {
                return Err(format!(
                    "提交包清单不一致：版本 {} 没有任何语言组",
                    v.id
                ));
            }
            let mut group_langs: HashSet<String> = HashSet::new();
            for g in &v.groups {
                let lang = g.language.trim().to_ascii_lowercase();
                if lang.is_empty() || !group_langs.insert(lang) {
                    return Err(format!(
                        "提交包清单不一致：版本 {} 的语言组重复或为空",
                        v.id
                    ));
                }
                if g.pages.is_empty() {
                    return Err(format!(
                        "提交包清单不一致：版本 {} 的语言组 {} 没有任何页面",
                        v.id, g.language
                    ));
                }
                for pg in &g.pages {
                    if pg.fingerprint.is_empty() || pg.content_hash.is_empty() {
                        return Err(format!(
                            "提交包清单不一致：版本 {} 的语言组 {} 有页面缺少指纹或内容哈希",
                            v.id, g.language
                        ));
                    }
                }
            }
        }
        for e in &manifest.commit.entries {
            if !version_ids.contains(e.entry.version_id.as_str()) {
                return Err(
                    "提交包清单不一致：索引条目引用了未声明的版本".into(),
                );
            }
        }

        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(db_err)?;
        let attempt = || -> SResult<(String, String)> {
            // State re-check under the write lock (F4): the
            // pending check before the transaction cannot see a
            // concurrent review that landed this same submission
            // first. BEGIN IMMEDIATE serializes landings, so the
            // state read here is the committed truth — a second
            // approval of the same submission fails and rolls
            // back instead of landing a full duplicate set of
            // units / versions / entries.
            let fresh = self
                .get_submission(id)?
                .ok_or_else(|| "提交不存在".to_string())?;
            if fresh.state == "expired" {
                return Err(
                    "该提交已过期（待审超过保留天数，暂存已清理），不能落地，请提交人重新提交"
                        .into(),
                );
            }
            if !review_is_pending(&fresh.state) {
                return Err("该提交已处理，不能重复落地".into());
            }
            // The gate check repeats under the write lock
            // (the F4 pattern above): the state read outside
            // the transaction cannot see a concurrent gate
            // move, so the committed truth is re-judged here.
            if scope_review_tier(&fresh.scope) == "org"
                && fresh.state == "pending_dept"
            {
                return Err("该提交尚未通过部门审核，不能落地".into());
            }
            if fresh.state == "pending_dept"
                && self.submission_refreshes_org_entry(
                    &fresh.submitter_id,
                    fresh.source_index_id.as_deref(),
                )?
            {
                return Err(
                    "已发布到组织的演示归管理员管理，改可见范围或换内容须管理员审批，不能仅凭部门审核落地"
                        .into(),
                );
            }
            // Landing group: created once with root-department
            // view/use grants, reused afterwards (later grant
            // edits by an admin are never re-asserted).
            let group_id = match self
                .list_groups()?
                .into_iter()
                .find(|g| g.name == LANDING_GROUP_NAME)
            {
                Some(g) => g.id,
                None => {
                    let g = self.create_group(LANDING_GROUP_NAME)?;
                    for dept in self
                        .list_departments()?
                        .into_iter()
                        .filter(|d| d.parent_id.is_none())
                    {
                        self.add_grant(&g.id, "dept", &dept.id, "view")?;
                        self.add_grant(&g.id, "dept", &dept.id, "use")?;
                    }
                    g.id
                }
            };
            // ---- canonical build (line SR3-a manifest refactor) ----
            // The manifest is already canonical, so the build
            // consumes it natively: one enterprise module per
            // manifest module, one formal version per manifest
            // version (each language group's pages land one by
            // one through the import kernel's per-page step),
            // and the entries committed exactly as carried. No
            // legacy translation remains in this path.
            //
            // Stable enterprise identity (line B3): a manifest
            // module is adopted under its source identity
            // (submitter + source server + source module id,
            // see store_org_source). A source a previous
            // landing already adopted reuses that enterprise
            // module and its version chain — a re-submission
            // adds the new versions to the standing module
            // instead of minting a duplicate module set (the
            // 2 -> 4 duplicate landing). Only a source the
            // organization has never adopted mints a module,
            // and the adoption is recorded in the source
            // mapping inside this same transaction.
            let source_server = sub.source_server.trim().to_string();
            let mut module_map: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            // Per source module: whether its landed module
            // had to be recreated (the mapped module was
            // deleted since the last adoption).
            let mut module_recreated: std::collections::HashMap<String, bool> =
                std::collections::HashMap::new();
            for m in &manifest.modules {
                let prior = self.org_source_mapping(
                    &sub.submitter_id,
                    &source_server,
                    &m.id,
                )?;
                let standing = match &prior {
                    Some(rec) => crate::module_model::get_module(
                        &self.conn,
                        &rec.landed_module_id,
                    )
                    .map_err(db_err)?,
                    None => None,
                };
                let (landed_id, recreated) = match standing {
                    Some(module) => {
                        // The enterprise module keeps its
                        // group and folder; its name and
                        // description follow the newly
                        // approved package (the index-name
                        // rule below, applied to modules).
                        self.conn
                            .execute(
                                "UPDATE modules SET name=?2, description=?3 WHERE id=?1",
                                params![module.id, m.name, m.description],
                            )
                            .map_err(db_err)?;
                        (module.id, false)
                    }
                    None => {
                        let module =
                            crate::module_model::create_module_in_group(
                                &self.conn,
                                &m.name,
                                &m.description,
                                &group_id,
                                "",
                            )
                            .map_err(db_err)?;
                        (module.id, prior.is_some())
                    }
                };
                module_recreated.insert(m.id.clone(), recreated);
                module_map.insert(m.id.clone(), landed_id);
            }
            let mut version_map: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            // Per source module, the newest revision this
            // package adopts (the mapping's adopted_revision).
            let mut adopted: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            // The package's effective speaker notes per page
            // fingerprint, in landing order: page entities are
            // reused by fingerprint (the import kernel's
            // per-page step), and the notes belong to the
            // ENTITY, not to a version's reference — the first
            // occurrence of a fingerprint in this package is
            // the one whose notes create (or already created)
            // the entity, and every later occurrence's
            // notes_text is ignored by the landing itself.
            // The same-number identical check below must
            // therefore compare the standing version against
            // this landing-normalized form, not against each
            // occurrence's raw notes_text: a bundle carrying
            // 甲 1.0 (whose 甲二 entity was born with its
            // script) beside 甲 1.2 referencing the same 甲二
            // page with an empty notes_text lands 1.2 with the
            // entity's standing script, so re-landing that
            // very bundle is the same content and reuses —
            // judging the raw empty string against the
            // standing script misread it as a same-number
            // in-place edit and refused the refresh. A real
            // notes change still refuses: it moves the first
            // occurrence's notes (and, from a current client,
            // the fingerprint itself, which hashes the
            // notesSlide target), so the normalized sequence
            // differs from the standing one exactly as a
            // changed slide does.
            let mut effective_notes: std::collections::HashMap<&str, &str> =
                std::collections::HashMap::new();
            for v in &manifest.versions {
                for g in &v.groups {
                    for pg in &g.pages {
                        effective_notes
                            .entry(pg.fingerprint.as_str())
                            .or_insert(pg.notes_text.as_str());
                    }
                }
            }
            for v in &manifest.versions {
                let module_id = module_map[v.module_id.as_str()].clone();
                let normalized =
                    crate::store_org_source::normalize_formal_number(&v.number);
                if let Some(number) = &normalized {
                    let slot = adopted
                        .entry(v.module_id.clone())
                        .or_insert_with(|| number.clone());
                    if let (Ok(cur), Ok(new)) = (
                        crate::SemVer::parse(slot),
                        crate::SemVer::parse(number),
                    ) {
                        if new > cur {
                            *slot = number.clone();
                        }
                    }
                }
                // Single page-set upload (2026-12-20 upload
                // model): a package carrying exactly ONE
                // version of this module, and that version
                // exactly one language group, is the
                // "只传单个页面集" shape — the new version it
                // lands is composed of that group plus the
                // server current version's remaining groups
                // carried over (below). The manifest carries
                // no partial flag, so this shape is the
                //判读: a multi-version package (an index
                // bundle carrying history) or a multi-group
                // version is a full bundle exactly as
                // reviewed, and a language it omits stays
                // omitted (a removed language is not
                // resurrected).
                let partial_single_group = v.groups.len() == 1
                    && manifest
                        .versions
                        .iter()
                        .filter(|other| other.module_id == v.module_id)
                        .count()
                        == 1;
                // Version-chain reuse under the 2026-12-20
                // model (a local modification upload adds a
                // NEW version to the server module; editing
                // means drafting locally and submitting that
                // draft as a new version): a formal version
                // with this number already standing on the
                // reused module IS this package version's
                // landed counterpart ONLY when the content is
                // identical — the unchanged re-adoption an
                // index bundle carries beside its new
                // versions, reused untouched. The same number
                // with changed content is an in-place edit of
                // an already-published formal version, which
                // the new model abolishes: it is refused by
                // name below (the whole landing rolls back,
                // the submission stays pending) and the
                // submitter re-submits under a new number.
                // Refusing — rather than silently minting the
                // next number server-side — keeps the landed
                // number the one review saw (the
                // formalize-with-exact-number contract) and
                // the active-formal number uniqueness the
                // model stands on; no numbering policy is
                // invented here. A genuinely new number joins
                // the chain as a new formal version (the
                // None arm).
                let standing_version = match &normalized {
                    Some(number) => crate::module_model::list_versions(
                        &self.conn,
                        &module_id,
                    )
                    .map_err(db_err)?
                    .into_iter()
                    .find(|sv| {
                        sv.kind == crate::module_model::VersionKind::Formal
                            && sv.trashed_ms.is_none()
                            && sv.number.as_deref() == Some(number.as_str())
                    }),
                    None => None,
                };
                let landed_version_id = match standing_version {
                    Some(sv) => {
                        let mut identical = true;
                        let standing_langs: Vec<String> = self
                            .list_module_languages(&sv.id)?
                            .into_iter()
                            .map(|c| c.language)
                            .collect();
                        // A single page-set package is judged
                        // on the one group it carries: the
                        // standing version's other groups are
                        // exactly what composition carries
                        // over, so their absence from the
                        // package is not a change. A full
                        // bundle must match group for group.
                        if !partial_single_group
                            && standing_langs.len() != v.groups.len()
                        {
                            identical = false;
                        }
                        if identical {
                            for g in &v.groups {
                                let language =
                                    g.language.trim().to_ascii_lowercase();
                                let standing_pages =
                                    self.list_module_pages(&sv.id, &language)?;
                                let standing_seq: Vec<(&str, &str)> =
                                    standing_pages
                                        .iter()
                                        .map(|pg| {
                                            (
                                                pg.fingerprint.as_str(),
                                                pg.notes_text.as_str(),
                                            )
                                        })
                                        .collect();
                                // Landing-normalized (see
                                // effective_notes above): a
                                // repeated fingerprint carries
                                // its first occurrence's notes,
                                // the form the landing itself
                                // produces.
                                let package_seq: Vec<(&str, &str)> = g
                                    .pages
                                    .iter()
                                    .map(|pg| {
                                        (
                                            pg.fingerprint.as_str(),
                                            effective_notes
                                                .get(pg.fingerprint.as_str())
                                                .copied()
                                                .unwrap_or(
                                                    pg.notes_text.as_str(),
                                                ),
                                        )
                                    })
                                    .collect();
                                if standing_seq != package_seq {
                                    identical = false;
                                    break;
                                }
                            }
                        }
                        if !identical {
                            // Same number, changed content:
                            // refused, never edited in place
                            // (see the version-chain note
                            // above). The error names the
                            // remedy — draft locally, submit
                            // under a new number — and the
                            // landing transaction rolls back
                            // with the submission still
                            // pending, so the standing formal
                            // version every fixed entry pins
                            // is untouched.
                            let module_name = manifest
                                .modules
                                .iter()
                                .find(|m| m.id == v.module_id)
                                .map(|m| m.name.as_str())
                                .unwrap_or_default();
                            return Err(format!(
                                "模块「{module_name}」的正式版 {} 已在服务器存在且内容与提交包不同：本地修改须建草稿并以新版本号提交新版本，不能原位修改已发布的正式版，请改号后重新提交",
                                normalized.as_deref().unwrap_or(&v.number)
                            ));
                        } else {
                            // Identical re-adoption: still
                            // refresh the page mapping onto
                            // the standing entities.
                            for g in &v.groups {
                                let language =
                                    g.language.trim().to_ascii_lowercase();
                                let standing_pages =
                                    self.list_module_pages(&sv.id, &language)?;
                                for (pg, standing) in
                                    g.pages.iter().zip(standing_pages.iter())
                                {
                                    self.org_source_record_page(
                                        &sub.submitter_id,
                                        &source_server,
                                        &v.module_id,
                                        &v.id,
                                        &pg.source_page_id,
                                        &language,
                                        &module_id,
                                        &sv.id,
                                        &standing.id,
                                        normalized.as_deref().unwrap_or_default(),
                                    )?;
                                }
                            }
                        }
                        sv.id
                    }
                    None => {
                        let draft = crate::module_model::create_version(
                            &self.conn,
                            &module_id,
                            crate::module_model::VersionKind::Draft,
                            None,
                        )
                        .map_err(db_err)?;
                        for g in &v.groups {
                            let language =
                                g.language.trim().to_ascii_lowercase();
                            for pg in &g.pages {
                                let bytes =
                                    self.staged_file_get(id, &pg.content_hash)?;
                                let landed_page_id = self
                                    .land_page_package_into_version(
                                        &draft.id,
                                        &language,
                                        &bytes,
                                        &pg.fingerprint,
                                        &pg.notes_text,
                                    )?;
                                self.org_source_record_page(
                                    &sub.submitter_id,
                                    &source_server,
                                    &v.module_id,
                                    &v.id,
                                    &pg.source_page_id,
                                    &language,
                                    &module_id,
                                    &draft.id,
                                    &landed_page_id,
                                    normalized.as_deref().unwrap_or_default(),
                                )?;
                            }
                        }
                        // Single page-set composition
                        // (2026-12-20 model): the one uploaded
                        // group alone does not make the new
                        // version — the server current
                        // version's remaining language groups
                        // carry over into it, so the landed
                        // version is a complete bundle and no
                        // language silently drops out of the
                        // chain. "Current" is the standing
                        // latest-active-formal resolution
                        // (in-use pin honoured), read before
                        // this draft formalizes. Carried
                        // groups reference the standing page
                        // entities themselves (page identity
                        // is shared, the copy-version rule) —
                        // no bytes move and no source-page
                        // mapping is rewritten for pages the
                        // package did not carry. A first
                        // landing has no current version and
                        // composes nothing.
                        if partial_single_group {
                            let carried_language = v.groups[0]
                                .language
                                .trim()
                                .to_ascii_lowercase();
                            if let Some(current) =
                                crate::module_model::latest_active_formal_version(
                                    &self.conn,
                                    &module_id,
                                )
                                .map_err(db_err)?
                            {
                                for content in
                                    self.list_module_languages(&current.id)?
                                {
                                    if content.language == carried_language {
                                        continue;
                                    }
                                    let (_, group) =
                                        crate::module_model::ensure_language_group(
                                            &self.conn,
                                            &draft.id,
                                            &content.language,
                                        )
                                        .map_err(db_err)?;
                                    let pages = self.list_module_pages(
                                        &current.id,
                                        &content.language,
                                    )?;
                                    for (position, page) in
                                        pages.iter().enumerate()
                                    {
                                        self.conn
                                            .execute(
                                                "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance) VALUES(?1,?2,?3,?4,?5,'explicit')",
                                                params![
                                                    new_id("pref"),
                                                    group.id,
                                                    page.id,
                                                    position as i64,
                                                    now_ms()
                                                ],
                                            )
                                            .map_err(db_err)?;
                                    }
                                }
                            }
                        }
                        crate::module_model::formalize_version_with_number(
                            &self.conn,
                            &draft.id,
                            &v.number,
                        )
                        .map_err(db_err)?;
                        // The version's birth stamp is the one
                        // the package carried (for a bundled
                        // version, its earliest member's — the
                        // packaging's rule).
                        self.conn
                            .execute(
                                "UPDATE module_versions SET created_ms=?2 WHERE id=?1",
                                params![draft.id, v.created_ms],
                            )
                            .map_err(db_err)?;
                        draft.id
                    }
                };
                version_map.insert(v.id.clone(), landed_version_id);
            }
            // The source mapping itself, recorded in the
            // landing transaction: every adopted module
            // leaves with its source identity, adopted
            // revision and sync state on record.
            for m in &manifest.modules {
                self.org_source_record(
                    &sub.submitter_id,
                    &source_server,
                    &m.id,
                    &module_map[m.id.as_str()],
                    adopted.get(&m.id).map(|s| s.as_str()).unwrap_or_default(),
                    if module_recreated.get(&m.id).copied().unwrap_or(false) {
                        "recreated"
                    } else {
                        "synced"
                    },
                )?;
            }
            // Entries, in manifest order, committed as carried
            // (their policy and payload are already the
            // canonical entry's own). A follow-latest entry
            // must present, in its own language, exactly the
            // version review approved: resolved against the
            // just-landed module under the canonical rule
            // (greatest number among the language's carriers,
            // baseline walk), anything else fails the whole
            // landing and stays pending — the drift check. A
            // locked entry pins its reviewed version by
            // construction and needs no check. Slot collisions
            // between entries are the commit path's own
            // validation, applied below exactly as it applies
            // to an editor's commit.
            let base_order = self.base_lang_order();
            let mut entries: Vec<crate::module_model::ModuleIndexEntry> =
                Vec::new();
            for e in &manifest.commit.entries {
                let landed_version_id =
                    version_map[e.entry.version_id.as_str()].clone();
                let language = e.entry.language.trim().to_ascii_lowercase();
                if crate::module_model::entry_policy_is_latest(&e.entry.policy_json)
                {
                    let landed_version = crate::module_model::get_version(
                        &self.conn,
                        &landed_version_id,
                    )
                    .map_err(db_err)?
                    .ok_or_else(|| "提交包落地版本不存在".to_string())?;
                    let resolved =
                        crate::module_model::latest_active_formal_version_for_language(
                            &self.conn,
                            &landed_version.module_id,
                            &language,
                            &base_order,
                        )
                        .map_err(db_err)?;
                    match resolved {
                        Some(res) if res.version.id == landed_version_id => {}
                        _ => {
                            return Err(format!(
                                "提交包清单不一致：跟随最新条目落地后将展示与审核不一致的版本（条目解析版本 {}）",
                                e.entry.version_id
                            ));
                        }
                    }
                }
                let entry_json = self.remap_single_page_entry(manifest, &e.entry, &landed_version_id, &language)?;
                entries.push(crate::module_model::ModuleIndexEntry {
                    version_id: landed_version_id,
                    language,
                    policy_json: e.entry.policy_json.clone(),
                    entry_json,
                });
            }
            // Relay-model filing (user ruling 2026-12-04):
            // the folder name the content lived under on the
            // submitter's side resolves against this server's
            // own trees at landing time -- the index tree for
            // the landed index, the showroom tree for a newly
            // minted entry (an id the submitter pointed at
            // still wins for the entry). A name no folder here
            // carries leaves the content unfiled (「未分类」)
            // for the admin to sort out -- never misfiled,
            // never lost.
            let landing_index_folder =
                self.folder_id_by_name("index", &sub.folder_name)?;
            let landing_item_folder = match sub.folder_id.as_deref() {
                Some(f) if !f.is_empty() => Some(f.to_string()),
                _ => self.folder_id_by_name("showroom", &sub.folder_name)?,
            };
            // Source lineage: if this submitter's local index
            // already landed once as a canonical index, reuse
            // it -- the package becomes a new commit on it below
            // -- instead of minting a duplicate index. The index
            // keeps its original group and folder; its name
            // follows the newly approved package. (A pre-SR3-a
            // landing's legacy index is not reusable as a
            // canonical carrier: the package then lands on a
            // fresh canonical index, and the entry half of the
            // lineage below still refreshes the source's one
            // entry onto it.)
            let prior = match sub.source_index_id.as_deref() {
                Some(src_id) if !src_id.is_empty() => {
                    self.landed_source_canon_target(&sub.submitter_id, src_id)?
                }
                _ => None,
            };
            let index_id = match &prior {
                Some((existing, _)) => {
                    self.conn
                        .execute(
                            "UPDATE module_indexes SET name=?2 WHERE id=?1",
                            params![existing.as_str(), manifest.index_name],
                        )
                        .map_err(db_err)?;
                    existing.clone()
                }
                None => {
                    let index_id = new_id("idx");
                    self.conn
                        .execute(
                            "INSERT INTO module_indexes(id, name, group_id, folder_id, created_ms) VALUES(?1,?2,?3,?4,?5)",
                            params![
                                index_id,
                                manifest.index_name,
                                group_id,
                                landing_index_folder.clone().unwrap_or_default(),
                                now_ms()
                            ],
                        )
                        .map_err(db_err)?;
                    self.conn
                        .execute(
                            "INSERT INTO module_index_branches(index_id, name, head_commit_id, created_ms) VALUES(?1,'main',NULL,?2)",
                            params![index_id, now_ms()],
                        )
                        .map_err(db_err)?;
                    index_id
                }
            };
            let message = if manifest.commit.message.trim().is_empty() {
                "提交落地"
            } else {
                manifest.commit.message.as_str()
            };
            // The entries land through the standing commit path
            // (its caller-transaction form), so every commit-time
            // validation -- version slots, fixed purity, stable
            // entry IDs -- applies to a landing exactly as it
            // does to an editor's commit.
            let commit_id = crate::module_model::commit_index_entries_tx(
                &self.conn,
                &index_id,
                "main",
                &sub.submitter_name,
                message,
                &entries,
            )
            .map_err(db_err)?;
            // The publish freeze: the index's pin board over
            // this commit. The board resolves each entry at
            // freeze time, so the item publishes exactly the
            // reviewed version set, follow-latest entries
            // included (their drift was checked above) -- the
            // canonical counterpart of the legacy pin set.
            crate::module_model::set_index_pins_tx(
                &self.conn,
                &index_id,
                &commit_id,
                &base_order,
            )
            .map_err(db_err)?;
            // The publish strategy (line B2): the tier the
            // submitter chose rides the submission through
            // review and is recorded on the landed index
            // beside the freeze, in this same transaction —
            // approval lands exactly the tier that was
            // picked, never a silently re-tiered one. A
            // submission naming no tier (pre-B2) parses to
            // the default （始终最新）, the standing behaviour.
            let strategy = crate::module_model::PublishStrategy::parse(
                &sub.publish_strategy,
            )?;
            crate::module_model::set_index_publish_strategy(
                &self.conn,
                &index_id,
                strategy,
            )
            .map_err(db_err)?;
            // The complete-freeze manifest rides the same
            // publish freeze (line B2b): the displayed list
            // the board presents, captured inside this
            // landing transaction exactly as the standalone
            // publish freeze captures it — a landed item's
            // frozen list is the reviewed list, by hash
            // reference, from the moment it publishes.
            let frozen_presentation = self.read_canon_presentation_standing(
                &index_id,
                Some(&commit_id),
                None,
            )?;
            self.capture_frozen_manifest_in_tx(&frozen_presentation)?;
            // One showroom entry per landed source: a repeat
            // landing refreshes the existing entry and
            // re-anchors it -- explicitly, to this landing's
            // newly confirmed canonical index and commit --
            // instead of unpinning it into follow-the-head mode.
            // The formal version an item publishes therefore
            // only ever changes through a reviewed landing,
            // never by drift. A first landing (or an entry
            // permanently deleted since) inserts the entry the
            // same way.
            //
            // The existing entry is resolved independently of
            // the index-side reuse above (F3): when the landed
            // index was deleted, `prior` is None but the
            // lineage's entry half still names the one entry
            // this source owns -- refreshing it onto the new
            // index replaces the old live row instead of leaving
            // it live next to a second inserted entry. The
            // lookup also bypasses the trash overlay: a trashed
            // entry is refreshed in place and un-trashed below,
            // never shadowed by a duplicate that would collide
            // with it when restored.
            let prior_entry_id = match &prior {
                Some((_, entry)) => entry.clone(),
                None => match sub.source_index_id.as_deref() {
                    Some(src_id) if !src_id.is_empty() => {
                        self.landed_source_entry(&sub.submitter_id, src_id)?
                    }
                    _ => None,
                },
            };
            let prior_entry = prior_entry_id
                .as_ref()
                .and_then(|eid| self.get_showroom_any(eid).ok().flatten());
            let item_id = match &prior_entry {
                Some(entry) => {
                    // Refresh content and anchor (the entry may
                    // still carry the legacy anchor of a pre-SR3-a
                    // landing, or a deleted index's canonical
                    // anchor; either way it leaves with exactly
                    // one anchor kind -- the canonical one).
                    // State
                    // is NOT unconditionally revived (F3): a
                    // rejected entry stays rejected -- a
                    // submission approval refreshes content, it
                    // does not overrule a takedown. The review
                    // door that once could revive such an entry
                    // retired with the publish chain (line XM2;
                    // user ruling 2026-12-07 03:30: publish is
                    // gone, submission is the only road), and
                    // no replacement revival door exists -- a
                    // rejected SUBMISSION is remedied by fixing
                    // the local original and submitting a new
                    // package, never by reviving this row. Any
                    // other state publishes as before.
                    // Filing: a package that names no folder
                    // (no id, and its folder name matches
                    // nothing here) keeps the entry's standing
                    // filing — an admin's manual placement is
                    // never silently cleared back to 未分类 by
                    // a refresh that did not aim anywhere
                    // (user ruling 2026-12-20). A named folder
                    // still wins, as before.
                    let refresh_folder = landing_item_folder
                        .clone()
                        .or_else(|| entry.folder_id.clone());
                    self.conn
                        .execute(
                            "UPDATE showroom SET title=?2, intro=?3, canon_index_id=?4, canon_commit_id=?5, scope=?6, folder_id=?7, state=CASE WHEN state='rejected' THEN 'rejected' ELSE 'live' END WHERE id=?1",
                            params![
                                entry.id, sub.title, sub.intro, index_id, commit_id,
                                sub.scope, refresh_folder.as_deref(),
                            ],
                        )
                        .map_err(db_err)?;
                    // A trashed entry comes back as the source's
                    // single entry carrying this landing's
                    // content; leaving the overlay row in place
                    // would hide the refreshed entry and invite
                    // the duplicate this resolution exists to
                    // prevent.
                    if let Some(t) = self.trash_find("showroom", &entry.id)? {
                        self.trash_restore(&t.id)?;
                    }
                    entry.id.clone()
                }
                None => {
                    let rec = self.insert_showroom_canonical(
                        &sub.title,
                        &sub.intro,
                        &index_id,
                        &commit_id,
                        &sub.submitter_id,
                        "live",
                        landing_item_folder.as_deref(),
                        &sub.scope,
                    )?;
                    rec.id
                }
            };
            let reviewed_ms = now_ms();
            self.conn
                .execute(
                    "UPDATE showroom SET reviewed_by=?2, reviewed_ms=?3 WHERE id=?1",
                    params![item_id, reviewer, reviewed_ms],
                )
                .map_err(db_err)?;
            self.conn
                .execute(
                    "UPDATE submissions SET state='landed', landed_index_id=?2, landed_showroom_id=?3, reviewed_by=?4, reviewed_ms=?5, review_note='', land_error='' WHERE id=?1",
                    params![id, index_id, item_id, reviewer, reviewed_ms],
                )
                .map_err(db_err)?;
            // Reviewed-landing follow (line B3c, retained
            // under the 2026-12-20 upload model): every
            // module this landing adopted now stands at a
            // review-approved version — under the new model
            // that is the new version the upload added to
            // its chain (a composed single-group version
            // included) — so subscribed demos / products
            // follow in one pass inside this same
            // transaction, respecting each index's publish
            // strategy （未审不跟随 is the unreviewed seat;
            // frozen / fixed faces hold). The newest adopted
            // version per module is the candidate.
            for m in &manifest.modules {
                let landed_module_id = &module_map[m.id.as_str()];
                let mut candidate: Option<(String, String)> = None;
                for v in manifest
                    .versions
                    .iter()
                    .filter(|v| v.module_id == m.id)
                {
                    let number = crate::store_org_source::normalize_formal_number(
                        &v.number,
                    )
                    .unwrap_or_else(|| v.number.clone());
                    let better = match &candidate {
                        None => true,
                        Some((_, cur)) => {
                            match (
                                crate::SemVer::parse(cur),
                                crate::SemVer::parse(&number),
                            ) {
                                (Ok(cur_v), Ok(new_v)) => new_v > cur_v,
                                _ => false,
                            }
                        }
                    };
                    if better {
                        candidate = Some((
                            version_map[v.id.as_str()].clone(),
                            number,
                        ));
                    }
                }
                if let Some((version_id, revision)) = candidate {
                    self.org_follow_on_reviewed_landing(
                        landed_module_id,
                        &version_id,
                        &revision,
                    )?;
                }
            }
            // The trail row rides this same transaction (A3):
            // an insert failure here rolls the whole landing
            // back and the submission stays pending, instead
            // of publishing content whose approval record was
            // lost after the commit.
            if let Some(ev) = event {
                self.insert_review_event(ev)?;
            }
            Ok((index_id, item_id))
        };
        match attempt() {
            Ok(v) => match self.conn.execute_batch("COMMIT") {
                Ok(()) => Ok(v),
                Err(e) => {
                    // A failed COMMIT leaves the manual
                    // transaction open on this connection
                    // (data-consistency audit F8, 2026-12-04):
                    // later is_autocommit paths would silently
                    // join the dangling transaction, and
                    // unchecked_transaction paths would fail
                    // in a chain ("cannot start a transaction
                    // within a transaction") until restart.
                    // Close it out best-effort, exactly like
                    // the Err arm below.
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

    pub fn trash_add(
        &self,
        kind: &str,
        object_id: &str,
        title: &str,
        origin: &str,
        deleted_by: &str,
    ) -> SResult<TrashRec> {
        // A history-version deck carries the composite
        // show@release id; the bin overlay must name the
        // show itself or the deck never hides (list reads
        // hide the base id) while success is reported.
        let object_id: &str = if kind == "showroom" {
            match object_id.split_once('@') {
                Some((show, release)) => {
                    if self.conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM showroom_release_shortcuts
                         WHERE showroom_id=?1 AND release_id=?2)",
                        params![show, release], |r| r.get::<_, bool>(0),
                    ).map_err(db_err)? {
                        return Err("请从演示页面删除快捷方式".into());
                    }
                    if self.get_showroom_release(show, release)?.is_none() {
                        return Err("演示条目不存在".into());
                    }
                    show
                }
                None => object_id,
            }
        } else {
            object_id
        };
        if let Some(existing) = self.trash_find(kind, object_id)? {
            return Ok(existing);
        }
        let rec = TrashRec {
            id: new_id("trs"),
            kind: kind.into(),
            object_id: object_id.into(),
            title: title.into(),
            origin: origin.into(),
            deleted_by: deleted_by.into(),
            deleted_ms: now_ms(),
        };
        self.conn
            .execute(
                "INSERT INTO trash_items(id, kind, object_id, title, origin, deleted_by, deleted_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    rec.id,
                    rec.kind,
                    rec.object_id,
                    rec.title,
                    rec.origin,
                    rec.deleted_by,
                    rec.deleted_ms
                ],
            )
            .map_err(db_err)?;
        Ok(rec)
    }

    pub fn trash_find(&self, kind: &str, object_id: &str) -> SResult<Option<TrashRec>> {
        // Perf line P7: was a whole-table trash_list() plus an
        // in-memory find on every call; UNIQUE(kind, object_id)
        // serves this lookup directly.
        self.conn
            .query_row(
                "SELECT id, kind, object_id, title, origin, deleted_by, deleted_ms FROM trash_items WHERE kind=?1 AND object_id=?2",
                params![kind, object_id],
                |r| {
                    Ok(TrashRec {
                        id: r.get(0)?,
                        kind: r.get(1)?,
                        object_id: r.get(2)?,
                        title: r.get(3)?,
                        origin: r.get(4)?,
                        deleted_by: r.get(5)?,
                        deleted_ms: r.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)
    }

    pub fn trash_list(&self) -> SResult<Vec<TrashRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, kind, object_id, title, origin, deleted_by, deleted_ms FROM trash_items ORDER BY deleted_ms DESC")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(TrashRec {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    object_id: r.get(2)?,
                    title: r.get(3)?,
                    origin: r.get(4)?,
                    deleted_by: r.get(5)?,
                    deleted_ms: r.get(6)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn trash_get(&self, id: &str) -> SResult<TrashRec> {
        // Perf line P7: primary-key lookup instead of a
        // whole-table trash_list() plus in-memory find.
        self.conn
            .query_row(
                "SELECT id, kind, object_id, title, origin, deleted_by, deleted_ms FROM trash_items WHERE id=?1",
                params![id],
                |r| {
                    Ok(TrashRec {
                        id: r.get(0)?,
                        kind: r.get(1)?,
                        object_id: r.get(2)?,
                        title: r.get(3)?,
                        origin: r.get(4)?,
                        deleted_by: r.get(5)?,
                        deleted_ms: r.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| "trash item not found".to_string())
    }

    /// The object ids currently hidden by the trash, for one kind.
    pub fn trashed_ids(&self, kind: &str) -> SResult<std::collections::HashSet<String>> {
        // Perf line P7: the kind filter runs in SQL (the
        // UNIQUE(kind, object_id) index leads with kind)
        // instead of loading every trash row and filtering in
        // memory — list_showroom pays this on every refresh.
        let mut stmt = self
            .conn
            .prepare("SELECT object_id FROM trash_items WHERE kind=?1")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![kind], |r| r.get::<_, String>(0))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows.into_iter().collect())
    }

    /// Restore: drop the overlay row; the object reappears in its
    /// normal lists exactly as it was.
    pub fn trash_restore(&self, id: &str) -> SResult<TrashRec> {
        let rec = self.trash_get(id)?;
        self.conn
            .execute("DELETE FROM trash_items WHERE id=?1", params![rec.id])
            .map_err(db_err)?;
        Ok(rec)
    }

    /// Purge: permanently delete the object (cascade per kind), then
    /// drop the overlay row. Returns the purged trash record.
    /// Showroom and product kinds remain (a cached/local
    /// product copy deletes into the trash, 2026-12-15;
    /// retire batch 5: the
    /// unit / index / version overlay kinds retired with
    /// the old model — canonical modules, versions and
    /// indexes purge through their own bins, never this
    /// overlay); a stock row of a retired kind refuses by
    /// name.
    pub fn trash_purge(&self, id: &str) -> SResult<TrashRec> {
        let rec = self.trash_get(id)?;
        let oid = rec.object_id.as_str();
        // One transaction for the whole cascade (audit M3): a
        // failure midway used to leave the object half-deleted
        // but still listed.
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        match rec.kind.as_str() {
            "showroom" => {
                tx.execute(
                    "DELETE FROM library_entries WHERE item_kind = 'showroom' AND item_id = ?1",
                    params![oid],
                )
                .map_err(db_err)?;
                tx.execute(
                    "DELETE FROM shares WHERE item_kind = 'showroom' AND item_id = ?1",
                    params![oid],
                )
                .map_err(db_err)?;
                let releases = tx.prepare(
                    "SELECT release_id FROM showroom_releases WHERE showroom_id=?1"
                ).map_err(db_err)?.query_map([oid], |r| r.get::<_,String>(0))
                    .map_err(db_err)?.collect::<Result<Vec<_>,_>>().map_err(db_err)?;
                // Explicit shortcut cleanup, not FK cascade alone.
                tx.execute("DELETE FROM showroom_release_shortcuts WHERE showroom_id=?1", [oid]).map_err(db_err)?;
                tx.execute("DELETE FROM showroom_releases WHERE showroom_id=?1", [oid]).map_err(db_err)?;
                for release in releases {
                    self.collect_detached_release(&release)?;
                }
                tx.execute("DELETE FROM showroom WHERE id = ?1", params![oid])
                    .map_err(db_err)?;
            }
            "product" => {
                tx.execute(
                    "DELETE FROM product_materials WHERE product_id = ?1",
                    params![oid],
                )
                .map_err(db_err)?;
                tx.execute("DELETE FROM products WHERE id = ?1", params![oid])
                    .map_err(db_err)?;
            }
            other => return Err(format!("unknown trash kind: {other}")),
        }
        tx.execute("DELETE FROM trash_items WHERE id=?1", params![rec.id])
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(rec)
    }
}
