//! Notification storage (message center), split out of
//! `store.rs` along its section banners (structure audit
//! 2026-12-01). Every item is an `impl Store` block; the move
//! is byte-equivalent and no call site changes.

use crate::auth::{new_id, now_ms};
use crate::model::IndexEntry;
use crate::semver::SemVer;
use crate::store::*;
use crate::text::slide_full_text;
use rusqlite::{params, Connection, OptionalExtension};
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
                "SELECT id, user_id, kind, title, body, ref_kind, ref_id, created_ms, read, source FROM notifications WHERE user_id=?1 AND created_ms>?2 ORDER BY created_ms DESC, rowid DESC LIMIT 500",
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
            if sub.state != "pending" {
                continue;
            }
            count += 1;
            bytes += self.submission_staged_bytes(&sub.id);
        }
        Ok((count, bytes))
    }

    /// The server index (and showroom entry) a submitter's local
    /// index already landed as, if any. The mapping key is
    /// (submitter_id, source_index_id): the client-side id is only
    /// ever trusted together with the submitter who recorded it,
    /// never resolved on its own. The submissions rows themselves
    /// are the mapping record — every landed row stamps
    /// landed_index_id / landed_showroom_id — so no separate
    /// mapping table exists; the newest landed row wins. Returns
    /// None when the source never landed, or when the landed index
    /// has since been deleted or trashed; the caller then lands
    /// fresh, exactly as a first submission.
    pub fn landed_source_target(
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
        if self.get_index(&index_id).is_err() {
            return Ok(None);
        }
        if self.trash_find("index", &index_id)?.is_some() {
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

    /// One showroom row by id, WITHOUT the trash overlay filter
    /// `get_showroom` applies (F3): landing needs the row even
    /// while it is trashed, so it can refresh (and un-trash) the
    /// single entry a source owns instead of inserting a second
    /// one that would collide with it on restore.
    pub fn get_showroom_any(&self, id: &str) -> SResult<Option<ShowroomRec>> {
        self.conn
            .query_row(
                "SELECT id, title, intro, source_index_id, commit_id, submitted_by, state, created_ms, scope, review_note, reviewed_by, reviewed_ms, folder_id FROM showroom WHERE id=?1",
                params![id],
                |r| {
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
                    })
                },
            )
            .optional()
            .map_err(db_err)
    }

    /// The landing transaction (design §6.3): rebuild a pending
    /// submission's package as organization content — units,
    /// renditions, versions, an index with its pinned commit, and
    /// a live showroom entry — and stamp the submission landed.
    /// All database writes run inside one SQLite transaction: any
    /// failure rolls the whole landing back, leaving the
    /// submission pending (the caller records the reason via
    /// `set_submission_land_error`) and the staged package intact.
    /// Fragment bytes move through the content-addressed store
    /// (`insert_version` → `file_put`); files written before a
    /// rollback stay in the CAS as unreferenced orphans, harmless
    /// by construction (content-addressed, deduplicated, never
    /// served without a version row pointing at them). Ids are
    /// re-minted server-side (design §9 R4); a Locked entry
    /// re-locks onto the landed counterpart of the version the
    /// package resolved for it. Source lineage: when the
    /// submitter's local index already landed once (see
    /// `landed_source_target`), the package lands as a new
    /// commit on that same server index and refreshes its
    /// single showroom entry, explicitly re-pinning it to the
    /// landing's new commit and its reviewed version set — so
    /// the entry's formal version only ever changes through a
    /// reviewed landing, never by following the head — instead
    /// of minting a duplicate index and entry. When the landed
    /// index is no longer reusable (trashed or deleted), the
    /// package lands on a fresh index but still refreshes the
    /// source's existing entry (see `landed_source_entry`), so
    /// a source never owns two entries.
    pub fn land_submission(
        &self,
        id: &str,
        manifest: &SubmissionManifest,
        reviewer: &str,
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
        if sub.state != "pending" {
            return Err("该提交已处理，不能重复落地".into());
        }
        // Manifest consistency, checked before the transaction so
        // a malformed package fails fast and stays pending.
        if manifest.format != 1 {
            return Err("提交包格式版本不受支持".into());
        }
        if manifest.commit.entries.is_empty() {
            return Err("提交包没有任何条目".into());
        }
        let unit_ids: HashSet<&str> = manifest.units.iter().map(|u| u.id.as_str()).collect();
        let rendition_ids: HashSet<&str> =
            manifest.renditions.iter().map(|r| r.id.as_str()).collect();
        // No duplicate ids inside the manifest itself (audit
        // N7): the landing maps below key on id, so a repeated
        // unit id would mint a second block the map overwrites
        // — an empty orphan in the landing group — and a
        // repeated version id would land the same number twice
        // on one rendition.
        if unit_ids.len() != manifest.units.len() {
            return Err("提交包清单不一致：内容块 id 重复".into());
        }
        if rendition_ids.len() != manifest.renditions.len() {
            return Err("提交包清单不一致：rendition id 重复".into());
        }
        let version_ids: HashSet<&str> =
            manifest.versions.iter().map(|v| v.id.as_str()).collect();
        if version_ids.len() != manifest.versions.len() {
            return Err("提交包清单不一致：版本 id 重复".into());
        }
        for r in &manifest.renditions {
            if !unit_ids.contains(r.unit_id.as_str()) {
                return Err(format!(
                    "提交包清单不一致：rendition {} 引用了未声明的内容块",
                    r.id
                ));
            }
        }
        for v in &manifest.versions {
            if !rendition_ids.contains(v.rendition_id.as_str()) {
                return Err(format!(
                    "提交包清单不一致：版本 {} 引用了未声明的 rendition",
                    v.id
                ));
            }
        }

        // Only a formally published version may land. The
        // version status set is normal | recalled | draft
        // (model::VersionStatus): a recalled version can never
        // be a resolution result, a draft is not yet published
        // (and resolves like any surviving version once landed,
        // so it must never enter as one), and an unrecognized
        // status fails closed. The submitting client refuses
        // all three when building the package; landing re-checks
        // because the manifest is client-supplied. Every version
        // in the package is an entry's resolution result, so
        // gating the whole set gates exactly what review saw.
        for v in &manifest.versions {
            match v.status.as_str() {
                "normal" => {}
                "recalled" => {
                    return Err(format!(
                        "提交包清单不一致：版本 {} 已被召回，不能作为条目解析结果",
                        v.id
                    ));
                }
                "draft" => {
                    return Err(format!(
                        "提交包清单不一致：版本 {} 仍是草稿，未正式发布，不能落地",
                        v.id
                    ));
                }
                other => {
                    return Err(format!(
                        "提交包清单不一致：版本 {} 的状态无法识别（{other}）",
                        v.id
                    ));
                }
            }
        }
        for e in &manifest.commit.entries {
            if !unit_ids.contains(e.entry.unit_id.0.as_str())
                || !rendition_ids.contains(e.entry.rendition_id.0.as_str())
            {
                return Err(
                    "提交包清单不一致：索引条目引用了未声明的内容块或 rendition".into(),
                );
            }
            // Ownership, not just existence: the entry's
            // rendition must belong to the entry's unit, and the
            // version the entry resolved to (the exact version
            // review saw) must belong to the entry's rendition.
            // The submitting client checks both, but the
            // manifest is client-supplied input — landing
            // re-checks rather than trusting it, or a package
            // could pair an entry with another rendition's
            // version and land content review never saw for
            // this entry.
            let r = manifest
                .renditions
                .iter()
                .find(|r| r.id == e.entry.rendition_id.0)
                .ok_or_else(|| {
                    "提交包清单不一致：索引条目引用了未声明的内容块或 rendition".to_string()
                })?;
            if r.unit_id != e.entry.unit_id.0 {
                return Err(
                    "提交包清单不一致：索引条目的 rendition 不属于其内容块".into(),
                );
            }
            let v = manifest
                .versions
                .iter()
                .find(|v| v.id == e.version_id)
                .ok_or_else(|| "提交包清单不一致：索引条目引用了未声明的版本".to_string())?;
            if v.rendition_id != e.entry.rendition_id.0 {
                return Err(format!(
                    "提交包清单不一致：条目解析的版本 {} 不属于其 rendition",
                    v.id
                ));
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
            if fresh.state != "pending" {
                return Err("该提交已处理，不能重复落地".into());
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
            let mut unit_map = std::collections::HashMap::new();
            for u in &manifest.units {
                let nu = self.create_unit(
                    &u.name,
                    None,
                    &group_id,
                    &sub.submitter_name,
                    &u.lead_lang,
                    &u.description,
                )?;
                if u.current_revision != 1 {
                    self.conn
                        .execute(
                            "UPDATE units SET current_revision=?2 WHERE id=?1",
                            params![nu.id, u.current_revision],
                        )
                        .map_err(db_err)?;
                }
                unit_map.insert(u.id.clone(), nu.id);
            }
            let mut rendition_map = std::collections::HashMap::new();
            for r in &manifest.renditions {
                let nr =
                    self.get_or_create_rendition(&unit_map[r.unit_id.as_str()], &r.form, &r.lang)?;
                rendition_map.insert(r.id.clone(), nr.id);
            }
            let mut version_map = std::collections::HashMap::new();
            for v in &manifest.versions {
                let bytes = self.staged_file_get(id, &v.fragment_hash)?;
                let semver = SemVer::parse(&v.semver)?;
                // Statuses were gated before the transaction
                // (only formally published versions land), so
                // every version reaching this loop is "normal".
                let nv = self.insert_version_with_scripts(
                    &rendition_map[v.rendition_id.as_str()],
                    semver,
                    v.basis_revision,
                    &v.author,
                    &v.note,
                    &bytes,
                    &v.status,
                    Some(v.scripts.as_slice()),
                )?;
                if nv.created_ms != v.created_ms {
                    self.conn
                        .execute(
                            "UPDATE versions SET created_ms=?2 WHERE id=?1",
                            params![nv.id, v.created_ms],
                        )
                        .map_err(db_err)?;
                }
                version_map.insert(v.id.clone(), nv.id);
            }
            let mut entries: Vec<IndexEntry> = Vec::new();
            // The reviewed version of every entry, in entry
            // order — these become the showroom item's publish
            // pins below, so the formal version displays exactly
            // the set review confirmed, follow-latest entries
            // included (the landed index commit keeps its
            // follow-latest policies; only the showroom face is
            // pinned).
            let mut landed_pins: Vec<String> = Vec::new();
            for e in &manifest.commit.entries {
                let policy = match &e.entry.policy {
                    crate::model::EntryPolicy::FollowLatest => {
                        crate::model::EntryPolicy::FollowLatest
                    }
                    crate::model::EntryPolicy::Locked { .. } => {
                        crate::model::EntryPolicy::Locked {
                            version_id: crate::model::Id(
                                version_map[e.version_id.as_str()].clone(),
                            ),
                        }
                    }
                };
                entries.push(IndexEntry {
                    unit_id: crate::model::Id(unit_map[e.entry.unit_id.0.as_str()].clone()),
                    rendition_id: crate::model::Id(
                        rendition_map[e.entry.rendition_id.0.as_str()].clone(),
                    ),
                    // The landed entry is the same entry in a
                    // new library: its language-line stamp
                    // carries over verbatim (the landed
                    // versions are copies of the reviewed
                    // ones, languages unchanged).
                    lang: e.entry.lang.clone(),
                    policy,
                    locked_semver: e.entry.locked_semver.clone(),
                    excerpt_slots: e.entry.excerpt_slots.clone(),
                });
                landed_pins.push(version_map[e.version_id.as_str()].clone());
            }
            // Follow-latest entries keep their policy — following
            // is a post-landing behavior — but the landing itself
            // must display exactly what review approved: resolve
            // each landed follow-latest entry through the same
            // path the display faces use and require the reviewed
            // version's landed counterpart. A package whose
            // follow-latest resolution would drift at the landing
            // instant (extra versions of the rendition riding
            // along, a mis-paired pin) fails and stays pending.
            // Locked entries need no such check: they re-lock
            // onto the reviewed version by construction.
            for (e, landed) in manifest.commit.entries.iter().zip(entries.iter()) {
                if landed.policy != crate::model::EntryPolicy::FollowLatest {
                    continue;
                }
                let want = &version_map[e.version_id.as_str()];
                let resolved = self.resolve_entry_version(landed)?;
                match resolved {
                    Some(v) if v.id == *want => {}
                    _ => {
                        return Err(format!(
                            "提交包清单不一致：跟随最新条目落地后将展示与审核不一致的版本（条目解析版本 {}）",
                            e.version_id
                        ));
                    }
                }
            }
            let scope = if ["company", "parent_org", "dept_sub", "dept", "private"]
                .contains(&manifest.index_scope.as_str())
            {
                manifest.index_scope.as_str()
            } else {
                "company"
            };
            // Source lineage: if this submitter's local index
            // already landed once, reuse its server index — the
            // package becomes a new commit on its main branch
            // below — instead of minting a duplicate index. The
            // index keeps its original group; its name and scope
            // follow the newly approved package.
            let prior = match sub.source_index_id.as_deref() {
                Some(src_id) if !src_id.is_empty() => {
                    self.landed_source_target(&sub.submitter_id, src_id)?
                }
                _ => None,
            };
            let index_id = match &prior {
                Some((existing, _)) => {
                    self.conn
                        .execute(
                            "UPDATE indexes_tbl SET name=?2, scope=?3 WHERE id=?1",
                            params![existing.as_str(), manifest.index_name, scope],
                        )
                        .map_err(db_err)?;
                    self.conn
                        .execute(
                            "INSERT OR IGNORE INTO index_branches(index_id, name, head_commit, created_ms, created_by) VALUES(?1,'main',NULL,?2,?3)",
                            params![existing.as_str(), now_ms(), sub.submitter_name],
                        )
                        .map_err(db_err)?;
                    existing.clone()
                }
                None => {
                    let index_id = new_id("idx");
                    self.conn
                        .execute(
                            "INSERT INTO indexes_tbl(id, name, folder_id, group_id, maintainer, lifecycle, scope, created_ms) VALUES(?1,?2,NULL,?3,?4,'active',?5,?6)",
                            params![
                                index_id,
                                manifest.index_name,
                                group_id,
                                sub.submitter_name,
                                scope,
                                now_ms()
                            ],
                        )
                        .map_err(db_err)?;
                    self.conn
                        .execute(
                            "INSERT INTO index_branches(index_id, name, head_commit, created_ms, created_by) VALUES(?1,'main',NULL,?2,?3)",
                            params![index_id, now_ms(), sub.submitter_name],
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
            // The package pins one commit on the submitter's main
            // branch; it lands as the new index's main head.
            let commit =
                self.create_commit(&index_id, "main", &sub.submitter_name, message, entries)?;
            // One showroom entry per landed source: a repeat
            // landing refreshes the existing entry and re-pins it
            // — explicitly, to this landing's newly confirmed
            // commit and reviewed version set — instead of
            // unpinning it into follow-the-head mode. The formal
            // version an item publishes therefore only ever
            // changes through a reviewed landing, never by drift:
            // the item always points at a commit it confirmed,
            // with the pins to match. A first landing (or an
            // entry permanently deleted since) inserts the entry
            // the same way.
            //
            // The existing entry is resolved independently of
            // the index-side reuse above (F3): when the landed
            // index was trashed or deleted, `prior` is None but
            // the lineage's entry half still names the one entry
            // this source owns — refreshing it onto the new
            // index/commit replaces the old live row instead of
            // leaving it live next to a second inserted entry.
            // The lookup also bypasses the trash overlay: a
            // trashed entry is refreshed in place and un-trashed
            // below, never shadowed by a duplicate that would
            // collide with it when restored.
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
                    // Refresh content, pins and the source pointer
                    // (the entry may still name the trashed /
                    // deleted index it first landed with). State
                    // is NOT unconditionally revived (F3): a
                    // rejected entry stays rejected — a submission
                    // approval refreshes content, it does not
                    // overrule the showroom face's own takedown;
                    // re-publishing a rejected entry goes through
                    // showroom review. Any other state publishes
                    // as before.
                    self.conn
                        .execute(
                            "UPDATE showroom SET title=?2, intro=?3, source_index_id=?4, commit_id=?5, state=CASE WHEN state='rejected' THEN 'rejected' ELSE 'live' END WHERE id=?1",
                            params![entry.id, sub.title, sub.intro, index_id, commit.id],
                        )
                        .map_err(db_err)?;
                    self.set_showroom_pins(&entry.id, &commit.id, &landed_pins)?;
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
                    let rec = self.insert_showroom(
                        &sub.title,
                        &sub.intro,
                        Some(&index_id),
                        Some(&commit.id),
                        &sub.submitter_id,
                        "live",
                        sub.folder_id.as_deref(),
                        &sub.scope,
                    )?;
                    self.set_showroom_pins(&rec.id, &commit.id, &landed_pins)?;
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
            Ok((index_id, item_id))
        };
        match attempt() {
            Ok(v) => {
                self.conn.execute_batch("COMMIT").map_err(db_err)?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// Permanently delete a unit and everything it owns (versions
    /// and their tags, renditions, page bindings) — the cascade
    /// `trash_purge` runs for kind "unit", exposed for callers
    /// that remove a unit which was never trashed: the staged
    /// import (line ⑤) drops the one-page wrapper units of pages
    /// a section (or a caller-supplied block) absorbs, and of
    /// pages no block covers. Page ENTITIES are not touched: a
    /// page outlives every wrapper that referenced it.
    /// Merge a single-page unit into another unit's draft
    /// (content-wall card drag onto a card, user ruling
    /// 2026-11-25): the source's one page is appended to the END
    /// of the target lead rendition's working page sequence, and
    /// the source unit then dissolves — permanently, NOT through
    /// the trash. What moves is the reference layer: the page
    /// entity stays in the page store untouched, exactly like an
    /// import fold absorbing its wrapper units. The write stays
    /// inside the version system and lands by the same endpoint
    /// discipline as a page move: when the target has an
    /// unnumbered working draft, the page is appended to that
    /// row itself; when the head is a numbered draft, it is
    /// appended to that draft row itself (a draft is unpublished
    /// work — the in-place field updates `set_version_scripts`
    /// and `set_version_fragment_hash` are the precedent); when
    /// the head is published, a working draft is seeded from it
    /// at landing time and the page lands there — a numbered
    /// draft is never born here, and a published row is never
    /// touched.
    /// Guards, all checked before any write: the source must be
    /// a different unit whose lead working version holds exactly
    /// one already-split, entity-backed page; the target's
    /// working version must be fully entity-backed; and the
    /// source passes `delete_unit_permanent`'s publish-pin guard
    /// up front, so a merge can never half-land (page appended,
    /// source stuck) on a pinned source.
    pub fn merge_unit_page_into(
        &self,
        target_id: &str,
        source_id: &str,
        author: &str,
    ) -> SResult<VersionRec> {
        if target_id == source_id {
            return Err("不能把内容块并入它自己".into());
        }
        // --- source: one split page, entity-backed ---
        let src_unit = self.get_unit(source_id)?;
        let src_rends = self.list_renditions(&src_unit.id)?;
        let src_rend = src_rends.first().ok_or("源内容块暂无版本")?;
        let src_ver = self
            .latest_version(&src_rend.id)?
            .ok_or("源内容块暂无版本")?;
        if src_ver.pages.len() != 1 {
            return Err("只能把单页内容块并入其他内容块".into());
        }
        if src_ver.fragment_hash.is_empty() {
            return Err("源内容块尚未拆分完成，不能并入".into());
        }
        let src_page = src_ver.pages[0].clone();
        if src_page.id.is_empty() || self.get_page(&src_page.id)?.is_none() {
            return Err("源页面尚未实体化，不能并入".into());
        }
        // Publish-pin guard, up front (`delete_unit_permanent`
        // re-checks it at the dissolve step; the store's callers
        // are serialized, so the verdict cannot move between the
        // two reads).
        let pinned_live: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id JOIN versions v ON v.id = p.version_id JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = ?1 AND s.state = 'live'",
                params![source_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if pinned_live > 0 {
            return Err(
                "该内容块的版本正被演示厅条目钉为正式版，不能并入；请先更新该条目的演示推送或将其下架"
                    .into(),
            );
        }
        // --- target: resolve the landing row by the page-move
        // endpoint discipline (shared with
        // `snapshot_working_version`, so the undo pre-image names
        // the row this merge is about to touch). An existing
        // unnumbered working draft is asked first —
        // `latest_version` structurally skips working rows —
        // and is itself the landing row: the page joins the
        // draft the user is actually editing. Otherwise the
        // head decides: a draft head (possible only when the
        // line has no published version — drafts are
        // unnumbered and sink below every published row in
        // list order) is extended in place; a published head
        // is never touched — a working draft is seeded from
        // it at landing time (after every check below has
        // passed, so a refused merge writes nothing) and the
        // page lands there. The extended
        // sequence is built from `base` in all three cases: the
        // landing row itself in the first two, the published
        // head in the third (the seed is a verbatim copy of it).
        let tgt_unit = self.get_unit(target_id)?;
        let tgt_rends = self.list_renditions(&tgt_unit.id)?;
        let tgt_rend = tgt_rends.first().ok_or("目标内容块暂无版本")?;
        let (base, seed_first) =
            if let Some(w) = self.working_version(&tgt_rend.id)? {
                (w, false)
            } else {
                let head = self
                    .latest_version(&tgt_rend.id)?
                    .ok_or("目标内容块暂无版本")?;
                let seed = head.status != "draft";
                (head, seed)
            };
        if base.fragment_hash.is_empty() {
            return Err("目标内容块尚未拆分完成，不能并入".into());
        }
        if base.pages.iter().any(|p| p.id.is_empty()) {
            return Err("目标内容块含未实体化的页面，不能并入".into());
        }
        // --- build the extended sequence ---
        let mut pages: Vec<PageInfo> = base.pages.clone();
        pages.push(src_page);
        let mut scripts: Vec<String> = base.scripts.clone();
        scripts.resize(base.pages.len(), String::new());
        scripts.push(src_ver.scripts.first().cloned().unwrap_or_default());
        // Fragment + per-page texts from the page packages (the
        // import fold's assembly, generalized): the base
        // version's packages in reference order, then the source
        // page's own. Per-page texts feed only the search index
        // (`text_all`); scripts come from the stored rows above
        // so hand-edited scripts survive.
        let mut pkgs = self.version_page_packages(&base)?;
        if pkgs.len() != base.pages.len() {
            return Err("目标内容块的页面组包不完整，不能并入".into());
        }
        let src_pkgs = self.version_page_packages(&src_ver)?;
        if src_pkgs.len() != 1 {
            return Err("源页面的组包不完整，不能并入".into());
        }
        pkgs.extend(src_pkgs);
        let mut texts: Vec<String> = Vec::with_capacity(pkgs.len());
        for pkg in &pkgs {
            let slide_refs = crate::pptx::slides(pkg)?;
            let first = slide_refs.first().ok_or("页面组包缺少幻灯片")?;
            let xml = pkg.get_text(&first.part)?;
            texts.push(slide_full_text(&xml));
        }
        let frag = crate::assemble::assemble(&pkgs)?;
        let frag_bytes = frag.to_bytes()?;
        // --- land it in the draft layer: an in-place append to
        // the resolved draft row — the working draft, the
        // numbered draft head, or the working draft seeded from
        // the published head a moment ago. The UPDATE's status
        // guard keeps the write inside the draft layer: a row
        // published in the meantime refuses rather than being
        // rewritten, and a published row is never the target.
        let landing_id = if seed_first {
            self.seed_working_draft(&tgt_rend.id, author)?.id
        } else {
            base.id.clone()
        };
        let hash = self.file_put(&frag_bytes)?;
        let n = self
            .conn
            .execute(
                "UPDATE versions SET fragment_hash=?2, page_count=?3, pages_json=?4, text_all=?5, scripts_json=?6 WHERE id=?1 AND status IN ('draft','working')",
                params![
                    landing_id,
                    hash,
                    pages.len() as i64,
                    serde_json::to_string(&pages).unwrap_or_default(),
                    texts.join("\n"),
                    serde_json::to_string(&scripts).unwrap_or_default()
                ],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("目标草稿状态已变化，请重试".into());
        }
        let draft = self.get_version(&landing_id)?;
        // --- dissolve the source (its page entity stays) ---
        self.delete_unit_permanent(source_id)?;
        Ok(draft)
    }

    /// Merge a whole unit into NEW drafts of another unit
    /// (content-wall card drag onto a card, user ruling
    /// 2026-12-02 — the drag's landing half, superseding
    /// `merge_unit_page_into`'s for this gesture): EVERY
    /// language line of the source is born as its own fresh
    /// draft (status "draft") in the target's lead
    /// rendition — one draft for each rendition's latest
    /// version, and one more for each rendition's
    /// unnumbered working draft, whose pages merge in under
    /// the same ruling as a draft of their own — and the
    /// source unit then dissolves, exactly as in the
    /// single-page merge. No source page is left behind
    /// with the dissolved unit (user ruling 2026-12-03,
    /// option A: a multi-line source used to land only its
    /// lead line and lose the rest). Each draft is
    /// restamped with ITS source version's language (see
    /// `stamp_merged_draft_lang`): a draft never takes the
    /// landing rendition's birth language for a language it
    /// did not bring (the 2026-12-03 lost-language bug —
    /// the birth used to stamp the target rendition's
    /// language and the source's was never read).
    /// Nothing the target already holds is touched: no
    /// existing version is extended, seeded over or
    /// renumbered — and the new drafts are born UNNUMBERED
    /// (drafts carry no number, user ruling 2026-12-03):
    /// no number is reserved at birth; each draft takes
    /// its number only when it is published. The birth
    /// position puts each draft at the head of the display
    /// line. An unnumbered working draft the target may
    /// hold is left exactly as it stands — the drafts are
    /// born beside it, never over it.
    /// Source resolution and guards widen
    /// `merge_unit_page_into`'s discipline from one line
    /// to every line: each merged version must be fully
    /// split and every page entity-backed, all of it
    /// validated (and every fragment assembled) before
    /// the first birth, and the publish-pin guard runs up
    /// front, so the merge can never half-land (drafts
    /// born, source stuck). A page-less version (an empty
    /// receiving working draft) carries no pages to lose
    /// and is the one thing skipped.
    pub fn merge_unit_into_new_draft(
        &self,
        target_id: &str,
        source_id: &str,
        author: &str,
    ) -> SResult<Vec<VersionRec>> {
        if target_id == source_id {
            return Err("不能把内容块并入它自己".into());
        }
        // --- source: EVERY line's merge candidate — each
        // rendition's latest version, then its unnumbered
        // working draft (whose pages merge in as a draft
        // of their own, user ruling 2026-12-03). Each
        // candidate is validated and its fragment
        // assembled here, before any birth.
        let src_unit = self.get_unit(source_id)?;
        let src_rends = self.list_renditions(&src_unit.id)?;
        // One merge candidate: a source version plus
        // everything its draft's birth needs.
        struct MergeLine {
            pages: Vec<PageInfo>,
            texts: Vec<String>,
            scripts: Vec<String>,
            frag_bytes: Vec<u8>,
            lang: String,
        }
        let mut lines: Vec<MergeLine> = Vec::new();
        for rend in &src_rends {
            for ver in [
                self.latest_version(&rend.id)?,
                self.working_version(&rend.id)?,
            ]
            .into_iter()
            .flatten()
            {
                if ver.pages.is_empty() {
                    // A page-less version (an empty
                    // receiving working draft) has no
                    // pages to lose; it is not a merge
                    // candidate.
                    continue;
                }
                if ver.fragment_hash.is_empty() {
                    return Err("源内容块尚未拆分完成，不能并入".into());
                }
                for page in &ver.pages {
                    if page.id.is_empty() || self.get_page(&page.id)?.is_none() {
                        return Err("源页面尚未实体化，不能并入".into());
                    }
                }
                // Build the draft's fragment from the
                // source version's own page packages (the
                // merge's assembly discipline, the source's
                // packages alone): the draft's pages are
                // the source version's page references
                // verbatim, its scripts the source's.
                let pkgs = self.version_page_packages(&ver)?;
                if pkgs.len() != ver.pages.len() {
                    return Err("源内容块的页面组包不完整，不能并入".into());
                }
                let mut texts: Vec<String> = Vec::with_capacity(pkgs.len());
                for pkg in &pkgs {
                    let slide_refs = crate::pptx::slides(pkg)?;
                    let first = slide_refs.first().ok_or("页面组包缺少幻灯片")?;
                    let xml = pkg.get_text(&first.part)?;
                    texts.push(slide_full_text(&xml));
                }
                let frag = crate::assemble::assemble(&pkgs)?;
                let frag_bytes = frag.to_bytes()?;
                let mut scripts: Vec<String> = ver.scripts.clone();
                scripts.resize(ver.pages.len(), String::new());
                // The draft's language: the source
                // version's own resolved language (the
                // binding_lang_of precedence — the
                // version's stamp, its rendition's birth
                // language behind an empty stamp, Chinese
                // last).
                let lang = self.binding_lang_of(&ver.id);
                lines.push(MergeLine {
                    pages: ver.pages.clone(),
                    texts,
                    scripts,
                    frag_bytes,
                    lang,
                });
            }
        }
        if lines.is_empty() {
            return Err("源内容块暂无版本".into());
        }
        // Publish-pin guard, up front, verbatim.
        let pinned_live: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id JOIN versions v ON v.id = p.version_id JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = ?1 AND s.state = 'live'",
                params![source_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if pinned_live > 0 {
            return Err(
                "该内容块的版本正被演示厅条目钉为正式版，不能并入；请先更新该条目的演示推送或将其下架"
                    .into(),
            );
        }
        // --- target: the lead rendition, the merge's own
        // resolution. No landing row is resolved — the
        // drafts are born beside the line, not into it, so
        // nothing the target holds is read for writing.
        let tgt_unit = self.get_unit(target_id)?;
        let tgt_rends = self.list_renditions(&tgt_unit.id)?;
        let tgt_rend = tgt_rends.first().ok_or("目标内容块暂无版本")?;
        // --- birth one unnumbered draft per source line.
        // Drafts carry no number (user ruling 2026-12-03):
        // nothing is reserved at birth, so the drafts land
        // in source-line order by birth position alone. The
        // basis revision follows the seam birth's rule: the
        // line head's (any head — a basis is meaningful on
        // an unnumbered row too), or the unit's current
        // revision when the line has no version at all.
        let note = format!("由《{}》拖入新建的草稿", src_unit.name);
        let mut created: Vec<VersionRec> = Vec::with_capacity(lines.len());
        for line in &lines {
            let basis_revision = match self.latest_version(&tgt_rend.id)? {
                Some(head) => head.basis_revision,
                None => tgt_unit.current_revision,
            };
            let draft = self.insert_draft_from_pages(
                &tgt_rend.id,
                basis_revision,
                author,
                &note,
                &line.pages,
                &line.texts,
                &line.scripts,
                &line.frag_bytes,
            )?;
            let draft = self.stamp_merged_draft_lang(&draft, &line.lang)?;
            created.push(draft);
        }
        // --- dissolve the source (its page entities stay) ---
        self.delete_unit_permanent(source_id)?;
        Ok(created)
    }

    /// Mixed-language card-drag split (#30 card onto
    /// card, user ruling 2026-12-03): the composite the
    /// pure direct bind (`drag_bind_unit`) and the
    /// standing merge (`merge_unit_into_new_draft`) each
    /// cover half of. When the dragged card's binding
    /// GROUP carries BOTH a language the target group
    /// speaks (a shared line) and a language it does not
    /// (a foreign line), one drop splits by language:
    /// every shared line is born as a new numbered draft
    /// of the dropped-on target — the merge's per-line
    /// birth, verbatim discipline — and every foreign
    /// line is bound by reference to the target group's
    /// highest-priority-language line — the direct bind's
    /// pairing, verbatim discipline. A foreign line that
    /// shares its unit with a shared line cannot stay
    /// behind: its unit dissolves with the merge half, so
    /// the line is first split OUT into a new block of
    /// its own — a new unit whose first version is born
    /// formally published (status "normal", number
    /// 1.0.0, the import first-version number) referencing
    /// the SAME page entities, in its source unit's home,
    /// under its source unit's name. The published version
    /// it came from is never edited in place (the
    /// published-version red line): its page sequence is
    /// read, never rewritten, and the unit's dissolution
    /// removes its row exactly the way the standing
    /// merge's does. A foreign line whose unit carries no
    /// shared line needs no new home — it binds in place,
    /// exactly as in `drag_bind_unit`.
    ///
    /// The premise (the single-card yardstick, resolved
    /// per language LINE — one rendition's published
    /// surface): every unit of both binding groups stands
    /// untrashed and holds at least one published version;
    /// NO rendition of any of them holds more than one
    /// published version (a line with a version stack is
    /// the "which version would it bind" ambiguity the
    /// ruling excludes, and it declines the whole
    /// gesture); every published version is fully split
    /// and every one of its pages entity-backed. Drafts of
    /// either form neither count nor take part — on the
    /// target side, and on a source unit that stays. But
    /// a source unit the gesture will DISSOLVE must hold
    /// no page-bearing draft or working version: the
    /// standing merge would carry such a line along as a
    /// draft of its own, this gesture cannot bind or
    /// merge a draft line, and dissolving would silently
    /// drop it — so the gesture declines and the merge,
    /// which preserves it, runs instead. The publish-pin
    /// guard runs up front for every unit the gesture
    /// will dissolve (the merge's SQL, verbatim): a
    /// pinned source declines, so the fallback merge
    /// reports the guard in its own words rather than the
    /// gesture half-landing around it. Index pins on a
    /// dissolving unit's versions take the dissolution
    /// machine's standing disposition, exactly as in the
    /// merge: `delete_unit_permanent` does not gate on
    /// them, and the entries' read paths resolve or fall
    /// back as they already do. A gesture whose source
    /// side is not genuinely mixed (no shared line, or no
    /// foreign line) declines too — those are the pure
    /// bind's and the plain merge's cases, settled before
    /// and after this call in the client's order.
    ///
    /// Atomicity: everything is validated and every
    /// fragment assembled BEFORE the first write; the
    /// write phase then runs inside one transaction on
    /// the store's connection — the standing write
    /// entries join it (`delete_unit_permanent`'s own
    /// autocommit check takes its shared-handle branch) —
    /// so a failure mid-gesture rolls the whole gesture
    /// back instead of half-landing it. The undo is one
    /// composite entry (`undo_drag_mix_bind`): the
    /// dissolved units' pre-images, the created drafts'
    /// and split-out units' post-images, and the binding
    /// rows this call wrote.
    pub fn drag_mix_bind_unit(
        &self,
        target_id: &str,
        source_id: &str,
        author: &str,
    ) -> SResult<DragMixBindOutcome> {
        let declined = DragMixBindOutcome {
            landed: false,
            anchor_unit_id: String::new(),
            anchor_version_id: String::new(),
            created_versions: Vec::new(),
            created_units: Vec::new(),
            dissolved_unit_ids: Vec::new(),
            created_bindings: Vec::new(),
        };
        if target_id == source_id {
            return Err("不能把内容块拖到它自己上".into());
        }
        self.get_unit(target_id)?;
        self.get_unit(source_id)?;
        let src_group = self.binding_group_units(source_id)?;
        let tgt_group = self.binding_group_units(target_id)?;
        let same_group = src_group.len() == tgt_group.len()
            && src_group.iter().all(|u| tgt_group.contains(u));
        if same_group {
            // One group: the pure bind earlier in the
            // settlement order owns the re-pairing.
            return Ok(declined);
        }
        // ---- premise + line inventory (no writes) ----
        // One language line of one unit: its rendition's
        // ONE published version, the version's resolved
        // language, and the owning unit's row (a split-out
        // birth inherits its home from it).
        struct MixLine {
            unit: UnitRec,
            rendition_id: String,
            form: String,
            rend_lang: String,
            version: VersionRec,
            lang: String,
        }
        let trashed_units = self.trashed_ids("unit")?;
        let mut combined: Vec<String> = Vec::new();
        for u in src_group.iter().chain(tgt_group.iter()) {
            if !combined.contains(u) {
                combined.push(u.clone());
            }
        }
        let mut lines: Vec<MixLine> = Vec::new();
        for u in &combined {
            if trashed_units.contains(u) {
                return Ok(declined);
            }
            let unit = self.get_unit(u)?;
            let mut unit_lines = 0usize;
            for rend in self.list_renditions(u)? {
                let normals: Vec<VersionRec> = self
                    .list_versions(&rend.id)?
                    .into_iter()
                    .filter(|v| v.status == "normal")
                    .collect();
                if normals.len() > 1 {
                    return Ok(declined);
                }
                if let Some(ver) = normals.into_iter().next() {
                    if ver.pages.is_empty() || ver.fragment_hash.is_empty() {
                        return Ok(declined);
                    }
                    for page in &ver.pages {
                        if page.id.is_empty() || self.get_page(&page.id)?.is_none() {
                            return Ok(declined);
                        }
                    }
                    unit_lines += 1;
                    lines.push(MixLine {
                        unit: unit.clone(),
                        rendition_id: rend.id.clone(),
                        form: rend.form.clone(),
                        rend_lang: rend.lang.clone(),
                        lang: self.binding_lang_of(&ver.id),
                        version: ver,
                    });
                }
            }
            if unit_lines == 0 {
                return Ok(declined);
            }
        }
        let tgt_langs: HashSet<&str> = lines
            .iter()
            .filter(|l| tgt_group.contains(&l.unit.id))
            .map(|l| l.lang.as_str())
            .collect();
        let shared: Vec<&MixLine> = lines
            .iter()
            .filter(|l| {
                src_group.contains(&l.unit.id) && tgt_langs.contains(l.lang.as_str())
            })
            .collect();
        let foreign: Vec<&MixLine> = lines
            .iter()
            .filter(|l| {
                src_group.contains(&l.unit.id) && !tgt_langs.contains(l.lang.as_str())
            })
            .collect();
        if shared.is_empty() || foreign.is_empty() {
            return Ok(declined);
        }
        // The units the gesture dissolves: source units
        // owning at least one shared line, in group order.
        let mut dissolve: Vec<String> = Vec::new();
        for l in &shared {
            if !dissolve.contains(&l.unit.id) {
                dissolve.push(l.unit.id.clone());
            }
        }
        // Dissolution guards, up front (both decline — see
        // the header): no page-bearing draft/working line
        // rides a dissolving unit, and the merge's
        // publish-pin guard must pass for it.
        for u in &dissolve {
            for rend in self.list_renditions(u)? {
                for ver in self.list_versions(&rend.id)? {
                    if (ver.status == "draft" || ver.status == "working")
                        && !ver.pages.is_empty()
                    {
                        return Ok(declined);
                    }
                }
            }
            let pinned_live: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id JOIN versions v ON v.id = p.version_id JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = ?1 AND s.state = 'live'",
                    params![u],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if pinned_live > 0 {
                return Ok(declined);
            }
        }
        // The anchor line: the target group's
        // highest-priority language (the configured list's
        // order); the dropped-on unit wins a tie, then
        // unit id, then rendition id — the direct bind's
        // determinism, one level down (lines, not units).
        let codes = self.configured_lang_codes();
        let rank = |lang: &str| codes.iter().position(|c| c == lang).unwrap_or(usize::MAX);
        let mut anchor: Option<&MixLine> = None;
        for cand in lines.iter().filter(|l| tgt_group.contains(&l.unit.id)) {
            let better = match anchor {
                None => true,
                Some(cur) => {
                    let (rc, ru) = (rank(&cand.lang), rank(&cur.lang));
                    rc < ru
                        || (rc == ru
                            && ((cand.unit.id == target_id && cur.unit.id != target_id)
                                || ((cand.unit.id == target_id)
                                    == (cur.unit.id == target_id)
                                    && (cand.unit.id < cur.unit.id
                                        || (cand.unit.id == cur.unit.id
                                            && cand.rendition_id < cur.rendition_id)))))
                }
            };
            if better {
                anchor = Some(cand);
            }
        }
        let anchor = anchor.ok_or("目标内容块暂无版本")?;
        let anchor_unit = anchor.unit.id.clone();
        let anchor_ver = anchor.version.clone();
        let anchor_last = anchor_ver.pages.len() as i64 - 1;
        // The target's lead rendition — the merge births'
        // landing line (the merge's own resolution).
        let tgt_unit = self.get_unit(target_id)?;
        let tgt_rends = self.list_renditions(&tgt_unit.id)?;
        let tgt_rend = tgt_rends.first().ok_or("目标内容块暂无版本")?;
        // ---- build phase (no writes): every fragment ----
        // Per-page texts, the merge's computation: the
        // search text of a born version comes from its own
        // page packages, read here while nothing has moved.
        let line_texts = |ver: &VersionRec| -> SResult<Option<Vec<String>>> {
            let pkgs = self.version_page_packages(ver)?;
            if pkgs.len() != ver.pages.len() {
                return Ok(None);
            }
            let mut texts: Vec<String> = Vec::with_capacity(pkgs.len());
            for pkg in &pkgs {
                let slide_refs = crate::pptx::slides(pkg)?;
                let first = slide_refs.first().ok_or("页面组包缺少幻灯片")?;
                let xml = pkg.get_text(&first.part)?;
                texts.push(slide_full_text(&xml));
            }
            Ok(Some(texts))
        };
        // One merge birth per shared line: the draft's
        // fragment assembled from the line version's own
        // page packages, exactly as the merge assembles it.
        struct MergeBirth {
            pages: Vec<PageInfo>,
            texts: Vec<String>,
            scripts: Vec<String>,
            frag_bytes: Vec<u8>,
            lang: String,
            unit_name: String,
        }
        let mut merge_births: Vec<MergeBirth> = Vec::new();
        for l in &shared {
            let Some(texts) = line_texts(&l.version)? else {
                // The merge errors on an incomplete
                // package set; the composite declines so
                // the merge's own wording reaches the user.
                return Ok(declined);
            };
            let pkgs = self.version_page_packages(&l.version)?;
            let frag = crate::assemble::assemble(&pkgs)?;
            let mut scripts: Vec<String> = l.version.scripts.clone();
            scripts.resize(l.version.pages.len(), String::new());
            merge_births.push(MergeBirth {
                pages: l.version.pages.clone(),
                texts,
                scripts,
                frag_bytes: frag.to_bytes()?,
                lang: l.lang.clone(),
                unit_name: l.unit.name.clone(),
            });
        }
        // One split birth per foreign line of a DISSOLVING
        // unit (foreign lines of staying units bind in
        // place and need no birth). The born version's
        // page sequence is the source version's own, so
        // its fragment is the source version's stored
        // bytes, reused verbatim — nothing is reassembled
        // and nothing in the source version is rewritten.
        struct SplitBirth {
            pages: Vec<PageInfo>,
            texts: Vec<String>,
            scripts: Vec<String>,
            frag_bytes: Vec<u8>,
            lang: String,
            form: String,
            rend_lang: String,
            basis_revision: i64,
            unit: UnitRec,
        }
        let mut split_births: Vec<SplitBirth> = Vec::new();
        for l in &foreign {
            if !dissolve.contains(&l.unit.id) {
                continue;
            }
            let Some(texts) = line_texts(&l.version)? else {
                return Ok(declined);
            };
            let frag_bytes = self.version_fragment_bytes(&l.version)?;
            let mut scripts: Vec<String> = l.version.scripts.clone();
            scripts.resize(l.version.pages.len(), String::new());
            split_births.push(SplitBirth {
                pages: l.version.pages.clone(),
                texts,
                scripts,
                frag_bytes,
                lang: l.lang.clone(),
                form: l.form.clone(),
                rend_lang: l.rend_lang.clone(),
                basis_revision: l.version.basis_revision,
                unit: l.unit.clone(),
            });
        }
        // Rows that already stand under the anchor: the
        // pairing below re-adds idempotently, so only a
        // tuple absent here counts as created (the direct
        // bind's undo discipline).
        let existing: HashSet<(String, i64, String, i64)> = self
            .list_page_bindings(&anchor_unit)?
            .into_iter()
            .map(|b| (b.from_version_id, b.from_slot, b.to_version_id, b.to_slot))
            .collect();
        // ---- write phase: one transaction ----
        // Every standing entry below runs on this
        // connection and joins the transaction; any error
        // drops it and rolls the whole gesture back.
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let mut created_versions: Vec<VersionRec> = Vec::new();
        for b in &merge_births {
            // The merge half follows the merge's own
            // birth discipline (drafts carry no number —
            // user ruling 2026-12-03, the same rewrite
            // `merge_unit_into_new_draft` received): the
            // basis revision is the line head's (any
            // head), or the unit's current revision when
            // the line has no version at all; a number is
            // assigned only when the draft is published.
            let basis_revision = match self.latest_version(&tgt_rend.id)? {
                Some(head) => head.basis_revision,
                None => tgt_unit.current_revision,
            };
            let note = format!("由《{}》拖入新建的草稿", b.unit_name);
            let draft = self.insert_draft_from_pages(
                &tgt_rend.id,
                basis_revision,
                author,
                &note,
                &b.pages,
                &b.texts,
                &b.scripts,
                &b.frag_bytes,
            )?;
            let draft = self.stamp_merged_draft_lang(&draft, &b.lang)?;
            created_versions.push(draft);
        }
        let mut created_units: Vec<DragMixBindCreatedUnit> = Vec::new();
        let mut split_version_ids: Vec<String> = Vec::new();
        for b in &split_births {
            let nu = self.create_unit(
                &b.unit.name,
                b.unit.folder_id.as_deref(),
                &b.unit.group_id,
                &b.unit.maintainer,
                &b.lang,
                &b.unit.description,
            )?;
            let nr = self.get_or_create_rendition(&nu.id, &b.form, &b.rend_lang)?;
            let note = format!("由《{}》拖入拆分", b.unit.name);
            let ver = self.insert_version_from_pages(
                &nr.id,
                SemVer::new(1, 0, 0),
                b.basis_revision,
                author,
                &note,
                "normal",
                &b.pages,
                &b.texts,
                &b.scripts,
                Some(&b.frag_bytes),
            )?;
            // The birth stamps the new rendition's birth
            // language; the line's RESOLVED language is
            // the foreign line's own (a stamp override on
            // the source version outranks its rendition's
            // birth language there, so it does here) —
            // restamped with the merge draft's discipline.
            let ver = self.stamp_merged_draft_lang(&ver, &b.lang)?;
            split_version_ids.push(ver.id.clone());
            created_units.push(DragMixBindCreatedUnit {
                unit_id: nu.id,
                version_id: ver.id,
            });
        }
        // The pairing: every foreign line's pages against
        // the anchor line's sequence in order, excess onto
        // the anchor's last page — the direct bind's plan,
        // with split-out lines addressing their new
        // version and staying lines their standing one.
        let mut created_bindings: Vec<PageBindingRec> = Vec::new();
        let mut split_cursor = 0usize;
        for l in &foreign {
            let to_ver = if dissolve.contains(&l.unit.id) {
                let id = split_version_ids[split_cursor].clone();
                split_cursor += 1;
                id
            } else {
                l.version.id.clone()
            };
            for (i, page) in l.version.pages.iter().enumerate() {
                let from_slot = (i as i64).min(anchor_last);
                let rec = self.add_cross_page_binding(
                    &anchor_unit,
                    &anchor_ver.id,
                    from_slot,
                    &to_ver,
                    i as i64,
                    &page.id,
                    author,
                )?;
                if !existing.contains(&(
                    rec.from_version_id.clone(),
                    rec.from_slot,
                    rec.to_version_id.clone(),
                    rec.to_slot,
                )) {
                    created_bindings.push(rec);
                }
            }
        }
        // Dissolve last: the merge's own machine, pin
        // guard and all (re-checked inside, under the
        // transaction's view).
        for u in &dissolve {
            self.delete_unit_permanent(u)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(DragMixBindOutcome {
            landed: true,
            anchor_unit_id: anchor_unit,
            anchor_version_id: anchor_ver.id.clone(),
            created_versions,
            created_units,
            dissolved_unit_ids: dissolve,
            created_bindings,
        })
    }

    /// Restamp a just-born merge draft with its source
    /// version's resolved language. The birth itself
    /// stamps the landing rendition's birth language
    /// (every from-pages birth does — the shared hashed
    /// insert behind `insert_draft_from_pages` is the
    /// same body the import births use); the
    /// merge's draft must speak its SOURCE's language
    /// instead. `set_version_language` is the marking
    /// entry and refuses a language the configured list
    /// no longer carries; a merge PRESERVES an existing
    /// stamp rather than marking anew, so a source
    /// language the list has since dropped is written
    /// with the same UPDATE the marking entry performs —
    /// the stamp is never silently dropped over a
    /// settings edit.
    fn stamp_merged_draft_lang(
        &self,
        draft: &VersionRec,
        code: &str,
    ) -> SResult<VersionRec> {
        if draft.lang == code {
            return Ok(draft.clone());
        }
        if self.configured_lang_codes().iter().any(|c| c == code) {
            return self.set_version_language(&draft.id, code);
        }
        self.conn
            .execute(
                "UPDATE versions SET lang=?2 WHERE id=?1",
                params![draft.id, code],
            )
            .map_err(db_err)?;
        self.get_version(&draft.id)
    }

    pub fn delete_unit_permanent(&self, unit_id: &str) -> SResult<()> {
        // Same publish-pin guard as delete_version (pin audit
        // N1): permanently deleting a unit whose version a live
        // showroom item pins would silently re-resolve the item
        // onto a substitute. The staged import's wrapper units
        // are never published, so they never trip this.
        let pinned_live: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id JOIN versions v ON v.id = p.version_id JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = ?1 AND s.state = 'live'",
                params![unit_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if pinned_live > 0 {
            return Err(
                "该内容块的版本正被演示厅条目钉为正式版，不能彻底删除；请先更新该条目的演示推送或将其下架"
                    .into(),
            );
        }
        if self.conn.is_autocommit() {
            let tx = self.conn.unchecked_transaction().map_err(db_err)?;
            Self::delete_unit_rows(&tx, unit_id)?;
            tx.commit().map_err(db_err)
        } else {
            Self::delete_unit_rows(&self.conn, unit_id)
        }
    }

    /// The unit cascade itself, on a caller-provided
    /// connection handle so `trash_purge` can run it inside its
    /// own transaction. Attachments die with the unit (audit
    /// M3): their CAS files are content-addressed and shared,
    /// so only the rows go — a purged unit must not leave
    /// attachment rows pointing at nothing.
    pub(crate) fn delete_unit_rows(conn: &Connection, unit_id: &str) -> SResult<()> {
        conn.execute(
            "DELETE FROM version_tags WHERE version_id IN (SELECT v.id FROM versions v JOIN renditions r ON v.rendition_id = r.id WHERE r.unit_id = ?1)",
            params![unit_id],
        )
        .map_err(db_err)?;
        conn.execute(
            "DELETE FROM versions WHERE rendition_id IN (SELECT id FROM renditions WHERE unit_id = ?1)",
            params![unit_id],
        )
        .map_err(db_err)?;
        conn.execute("DELETE FROM renditions WHERE unit_id = ?1", params![unit_id])
            .map_err(db_err)?;
        conn.execute("DELETE FROM page_bindings WHERE unit_id = ?1", params![unit_id])
            .map_err(db_err)?;
        conn.execute(
            "DELETE FROM attachments WHERE parent_type = 'unit' AND parent_id = ?1",
            params![unit_id],
        )
        .map_err(db_err)?;
        conn.execute("DELETE FROM units WHERE id = ?1", params![unit_id])
            .map_err(db_err)?;
        Ok(())
    }

    pub fn trash_add(
        &self,
        kind: &str,
        object_id: &str,
        title: &str,
        origin: &str,
        deleted_by: &str,
    ) -> SResult<TrashRec> {
        if let Some(existing) = self.trash_find(kind, object_id)? {
            return Ok(existing);
        }
        if kind == "version" {
            // The delete-time face of delete_version's publish-pin
            // guard (pin audit N1, user ruling 2026-11-25): a
            // version a live showroom item pins as its formal
            // version is refused at the trash door itself, with
            // the guard's own wording — hiding it would leave the
            // item pinned to a version its owner believes deleted.
            // The guard lives here so both faces (local dispatch
            // and the server handler) inherit it from the one call
            // they share; delete_version's own check is untouched.
            let pinned_live: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id WHERE p.version_id = ?1 AND s.state = 'live'",
                    params![object_id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if pinned_live > 0 {
                return Err(
                    "该版本正被演示厅条目钉为正式版，不能删除；请先更新该条目的演示推送或将其下架"
                        .into(),
                );
            }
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
        Ok(self
            .trash_list()?
            .into_iter()
            .find(|t| t.kind == kind && t.object_id == object_id))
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
        self.trash_list()?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| "trash item not found".to_string())
    }

    /// The object ids currently hidden by the trash, for one kind.
    pub fn trashed_ids(&self, kind: &str) -> SResult<std::collections::HashSet<String>> {
        Ok(self
            .trash_list()?
            .into_iter()
            .filter(|t| t.kind == kind)
            .map(|t| t.object_id)
            .collect())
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
    pub fn trash_purge(&self, id: &str) -> SResult<TrashRec> {
        let rec = self.trash_get(id)?;
        let oid = rec.object_id.as_str();
        // One transaction for the whole cascade (audit M3): a
        // failure midway used to leave the object half-deleted
        // but still listed. Pin bookkeeping (pin audit N1) is
        // part of the cascade: a unit whose version a live item
        // pins is refused (the same guard delete_unit_permanent
        // carries — the baseline purge reached it through that
        // call; the row-level split must not lose the guard),
        // and a dying showroom item's pin rows die with it
        // (whole pin sets of a removed item have no positional
        // side effects on other items).
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        match rec.kind.as_str() {
            "unit" => {
                let pinned_live: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id JOIN versions v ON v.id = p.version_id JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = ?1 AND s.state = 'live'",
                        params![oid],
                        |r| r.get(0),
                    )
                    .map_err(db_err)?;
                if pinned_live > 0 {
                    return Err(
                        "该内容块的版本正被演示厅条目钉为正式版，不能彻底删除；请先更新该条目的演示推送或将其下架"
                            .into(),
                    );
                }
                Self::delete_unit_rows(&tx, oid)?;
            }
            "index" => {
                // Showroom items sourced from this index can
                // never resolve again; they die with it, along
                // with their library / share rows.
                tx.execute(
                    "DELETE FROM showroom_pins WHERE showroom_id IN (SELECT id FROM showroom WHERE source_index_id = ?1)",
                    params![oid],
                )
                .map_err(db_err)?;
                tx.execute(
                    "DELETE FROM library_entries WHERE item_kind = 'showroom' AND item_id IN (SELECT id FROM showroom WHERE source_index_id = ?1)",
                    params![oid],
                )
                .map_err(db_err)?;
                tx.execute(
                    "DELETE FROM shares WHERE item_kind = 'showroom' AND item_id IN (SELECT id FROM showroom WHERE source_index_id = ?1)",
                    params![oid],
                )
                .map_err(db_err)?;
                tx.execute(
                    "DELETE FROM showroom WHERE source_index_id = ?1",
                    params![oid],
                )
                .map_err(db_err)?;
                // Folder main-index pointers at the purged
                // index clear (the same cleanup
                // move_index_to_folder performs), its exports
                // and attachments go too.
                tx.execute(
                    "UPDATE folders SET main_index_id=NULL WHERE main_index_id = ?1",
                    params![oid],
                )
                .map_err(db_err)?;
                tx.execute("DELETE FROM exports WHERE index_id = ?1", params![oid])
                    .map_err(db_err)?;
                tx.execute(
                    "DELETE FROM attachments WHERE parent_type = 'index' AND parent_id = ?1",
                    params![oid],
                )
                .map_err(db_err)?;
                tx.execute(
                    "DELETE FROM index_branches WHERE index_id = ?1",
                    params![oid],
                )
                .map_err(db_err)?;
                tx.execute(
                    "DELETE FROM index_commits WHERE index_id = ?1",
                    params![oid],
                )
                .map_err(db_err)?;
                tx.execute("DELETE FROM index_tags WHERE index_id = ?1", params![oid])
                    .map_err(db_err)?;
                tx.execute("DELETE FROM indexes_tbl WHERE id = ?1", params![oid])
                    .map_err(db_err)?;
            }
            "showroom" => {
                tx.execute(
                    "DELETE FROM showroom_pins WHERE showroom_id = ?1",
                    params![oid],
                )
                .map_err(db_err)?;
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
                tx.execute("DELETE FROM showroom WHERE id = ?1", params![oid])
                    .map_err(db_err)?;
            }
            "version" => {
                // delete_version's cascade, inside this purge's
                // transaction, with its publish-pin guard first
                // (same query, same refusal): a version that went
                // to the trash unpinned can still have been pinned
                // since — by another item's re-push — and purging
                // it would silently re-resolve that item.
                let pinned_live: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id WHERE p.version_id = ?1 AND s.state = 'live'",
                        params![oid],
                        |r| r.get(0),
                    )
                    .map_err(db_err)?;
                if pinned_live > 0 {
                    return Err(
                        "该版本正被演示厅条目钉为正式版，不能彻底删除；请先更新该条目的演示推送或将其下架"
                            .into(),
                    );
                }
                tx.execute(
                    "DELETE FROM version_tags WHERE version_id=?1",
                    params![oid],
                )
                .map_err(db_err)?;
                tx.execute(
                    "DELETE FROM page_bindings WHERE from_version_id=?1 OR to_version_id=?1",
                    params![oid],
                )
                .map_err(db_err)?;
                let n = tx
                    .execute("DELETE FROM versions WHERE id=?1", params![oid])
                    .map_err(db_err)?;
                if n == 0 {
                    return Err("版本不存在".into());
                }
            }
            other => return Err(format!("unknown trash kind: {other}")),
        }
        tx.execute("DELETE FROM trash_items WHERE id=?1", params![rec.id])
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(rec)
    }
}
