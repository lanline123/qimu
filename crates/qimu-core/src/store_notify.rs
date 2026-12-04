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

/// One draft-route landing a merge's reference migration
/// keys on (user ruling 2026-12-03): a source rendition's
/// language line was born as the draft `draft_id` in the
/// target, so entries anchored on (`src_rendition_id`,
/// `lang`) are re-anchored to follow via
/// `target_rendition_id` while they wait for that draft.
pub(crate) struct DraftRefMove {
    pub src_rendition_id: String,
    pub lang: String,
    pub target_rendition_id: String,
    pub draft_id: String,
}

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
            if !review_is_pending(&sub.state) {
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
                // The version's own language stamp rides the
                // manifest (per-version language model): the
                // birth above stamped it with the landed
                // rendition's birth language, so a submitted
                // version whose own stamp differed (a
                // relabeled version) would silently revert to
                // the rendition's language here — restore the
                // stamp alongside created_ms. An empty
                // manifest stamp restores nothing: the birth
                // stamp stands, exactly as before the field
                // existed.
                if !v.lang.is_empty() && nv.lang != v.lang {
                    self.conn
                        .execute(
                            "UPDATE versions SET lang=?2 WHERE id=?1",
                            params![nv.id, v.lang],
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
                    // A provisional-wait mark does not land:
                    // the draft it waits for lives in the
                    // source library, not in this one.
                    provisional: None,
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
            // Relay-model filing (user ruling 2026-12-04):
            // the folder name the content lived under on the
            // submitter's side resolves against this server's
            // own trees at landing time — the index tree for
            // the landed index, the showroom tree for a newly
            // minted entry (an id the submitter pointed at
            // still wins for the entry). A name no folder here
            // carries leaves the content unfiled (「未分类」)
            // for the admin to sort out — never misfiled,
            // never lost.
            let landing_index_folder =
                self.folder_id_by_name("index", &sub.folder_name)?;
            let landing_item_folder = match sub.folder_id.as_deref() {
                Some(f) if !f.is_empty() => Some(f.to_string()),
                _ => self.folder_id_by_name("showroom", &sub.folder_name)?,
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
                            "INSERT INTO indexes_tbl(id, name, folder_id, group_id, maintainer, lifecycle, scope, created_ms) VALUES(?1,?2,?3,?4,?5,'active',?6,?7)",
                            params![
                                index_id,
                                manifest.index_name,
                                landing_index_folder,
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
                        landing_item_folder.as_deref(),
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
    ) -> SResult<(VersionRec, MergeRebinds)> {
        if target_id == source_id {
            return Err("不能把内容块并入它自己".into());
        }
        // --- source: one split page, entity-backed ---
        let src_unit = self.get_unit(source_id)?;
        let src_rends = self.list_renditions(&src_unit.id)?;
        // Every version id the source owns: the provisional
        // sweep's dead set (a mark naming any of them names
        // a draft this dissolve kills).
        let mut dead_drafts: HashSet<String> = HashSet::new();
        for rend in &src_rends {
            for ver in self.list_versions(&rend.id)? {
                dead_drafts.insert(ver.id);
            }
        }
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
        // The mutation segment runs under one transaction
        // guard (the `split_out_language_line` pattern): a
        // failure — or a crash — anywhere below rolls the
        // whole merge back, so a refused merge is a merge
        // that never happened: no seeded draft left behind,
        // no references re-anchored onto a surviving source,
        // and no undo record owed (the caller assembles one
        // only from a successful return, so failure keeps
        // the success path's bookkeeping by writing
        // nothing). The realistic trigger is not disk
        // failure but a second instance holding the write
        // lock past the busy timeout mid-segment. File
        // writes inside the segment (`file_put`) cannot
        // roll back; their residue is content-addressed
        // orphan files, which are harmless.
        let tx = if self.conn.is_autocommit() {
            Some(self.conn.unchecked_transaction().map_err(db_err)?)
        } else {
            None
        };
        let outcome = (|| -> SResult<(VersionRec, MergeRebinds)> {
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
        // --- re-anchor references standing on the source's
        // line onto the surviving module BEFORE the source
        // dissolves (user ruling 2026-12-03): the landing is
        // the target's draft row, which no entry may be
        // pinned to, so each affected entry follows the
        // target's newest published version of the line for
        // now, marked with the landing draft it waits for;
        // that draft's formalization re-pins it.
        let lang = self.binding_lang_of(&src_ver.id);
        let moves = vec![DraftRefMove {
            src_rendition_id: src_rend.id.clone(),
            lang: lang.clone(),
            target_rendition_id: self.follow_anchor_rendition(target_id, &lang)?,
            draft_id: landing_id.clone(),
        }];
        let rebinds =
            self.migrate_draft_route_refs(&moves, &dead_drafts, target_id, author)?;
        // --- dissolve the source (its page entity stays) ---
        self.delete_unit_permanent(source_id)?;
        Ok((draft, rebinds))
        })();
        match (outcome, tx) {
            (Ok(v), Some(tx)) => {
                tx.commit().map_err(db_err)?;
                Ok(v)
            }
            (Ok(v), None) => Ok(v),
            (Err(e), _) => Err(e),
        }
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
    /// References standing on the merged lines are
    /// re-anchored before the dissolve (user ruling
    /// 2026-12-03): an entry anchored on a merged line
    /// cannot be re-pinned to an unnumbered draft, so it
    /// follows the surviving module's newest published
    /// version of its line at once, marked with the draft
    /// it waits for — and that draft's formalization
    /// re-pins it (see `migrate_draft_route_refs`). The
    /// migration rides the return value so the merge's
    /// composite undo rolls it back with the merge.
    pub fn merge_unit_into_new_draft(
        &self,
        target_id: &str,
        source_id: &str,
        author: &str,
    ) -> SResult<(Vec<VersionRec>, MergeRebinds)> {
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
        // Every version id the source owns: the provisional
        // sweep's dead set (a mark naming any of them names
        // a draft this dissolve kills).
        let mut dead_drafts: HashSet<String> = HashSet::new();
        for rend in &src_rends {
            for ver in self.list_versions(&rend.id)? {
                dead_drafts.insert(ver.id);
            }
        }
        // One merge candidate: a source version plus
        // everything its draft's birth needs.
        struct MergeLine {
            pages: Vec<PageInfo>,
            texts: Vec<String>,
            scripts: Vec<String>,
            frag_bytes: Vec<u8>,
            lang: String,
            rendition_id: String,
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
                    rendition_id: rend.id.clone(),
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
        // The mutation segment runs under one transaction
        // guard (the `split_out_language_line` pattern), for
        // the same reason as in `merge_unit_page_into`: every
        // birth, the re-anchor and the dissolve commit or roll
        // back together, so the caller — which assembles the
        // undo record only from a successful return — never
        // owes one for a merge that did not happen.
        let tx = if self.conn.is_autocommit() {
            Some(self.conn.unchecked_transaction().map_err(db_err)?)
        } else {
            None
        };
        let outcome = (|| -> SResult<(Vec<VersionRec>, MergeRebinds)> {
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
        // The reference migration's moves: one per
        // (source rendition, language) — the FIRST draft
        // born for the line (the rendition's latest version
        // precedes its working draft in `lines`, so the
        // published line's draft is the one entries wait
        // for when both exist).
        let mut move_keys: Vec<(String, String, String)> = Vec::new();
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
            if !move_keys
                .iter()
                .any(|(r, l, _)| r == &line.rendition_id && l == &line.lang)
            {
                move_keys.push((
                    line.rendition_id.clone(),
                    line.lang.clone(),
                    draft.id.clone(),
                ));
            }
            created.push(draft);
        }
        // --- re-anchor references standing on the merged
        // lines onto the surviving module BEFORE the source
        // dissolves (user ruling 2026-12-03): the landing is
        // an unnumbered draft, which no entry may be pinned
        // to, so each affected entry follows the target's
        // newest published version of its line for now and
        // carries the mark of the draft it waits for; the
        // draft's formalization re-pins it.
        let mut moves: Vec<DraftRefMove> = Vec::with_capacity(move_keys.len());
        for (src_rendition_id, lang, draft_id) in move_keys {
            let target_rendition_id = self.follow_anchor_rendition(target_id, &lang)?;
            moves.push(DraftRefMove {
                src_rendition_id,
                lang,
                target_rendition_id,
                draft_id,
            });
        }
        let rebinds =
            self.migrate_draft_route_refs(&moves, &dead_drafts, target_id, author)?;
        // --- dissolve the source (its page entities stay) ---
        self.delete_unit_permanent(source_id)?;
        Ok((created, rebinds))
        })();
        match (outcome, tx) {
            (Ok(v), Some(tx)) => {
                tx.commit().map_err(db_err)?;
                Ok(v)
            }
            (Ok(v), None) => Ok(v),
            (Err(e), _) => Err(e),
        }
    }

    /// Merge a whole unit into another unit by the
    /// DUAL-ROUTE rule (content-wall card drag onto a
    /// card, user ruling 2026-12-03): every language line
    /// of the source is judged against the target's
    /// language set first, then routed. A line whose
    /// language the target already speaks lands exactly
    /// the way `merge_unit_into_new_draft` lands it — a
    /// fresh UNNUMBERED draft in the target's lead
    /// rendition, stamped with the source line's own
    /// language — and so does every unpublished line in
    /// such a language: unpublished work (a working
    /// draft, a parked draft heading its line) in a
    /// language the target already speaks is never
    /// formalized by being dragged (the 16:26 ruling,
    /// standing for the colliding side). A line whose
    /// language the target does NOT speak takes the
    /// absorb route instead: the line's version is born
    /// whole in the target as a NORMAL version of the
    /// target's (form, language) rendition, so the source
    /// block's language version and the target's stand as
    /// counterparts at the CONTENT-BLOCK level. A
    /// PUBLISHED such line keeps the source version's
    /// number; an UNPUBLISHED such line — a working
    /// draft, a parked draft heading its line — is
    /// formalized by the drag (user ruling 2026-12-03
    /// 18:51, option B, aligning this route with the
    /// #31 in-page paths, whose involved drafts
    /// formalize in place): it takes its number through
    /// the binding same-number channel, the target
    /// counterpart's published number borrowed first and
    /// the standing publish numbering rule behind it, so
    /// the counterpart consumers — which only ever read
    /// published versions — see the line at once instead
    /// of reporting it unbound while it lies in the
    /// target as a draft. The
    /// counterpart fact is the version's own language
    /// stamp plus its home block — this route writes NO
    /// page_bindings rows and never calls the page
    /// binding entries (user ruling 2026-12-03: the
    /// pairing of pages is derived from their versions'
    /// counterpart relation, by position; page-level
    /// binding rows belong to the #31/#105 hand-binding
    /// operations alone). The resolution layer reads the
    /// pairing from the versions themselves (companion
    /// line qimu-blockpair).
    /// Both routes run inside the one gesture: source
    /// resolution, guards and fragment assembly are the
    /// merge's, verbatim — every candidate is validated
    /// and assembled before the first birth, the
    /// publish-pin guard runs up front, and the source
    /// dissolves last — so the gesture can never
    /// half-land, and a source speaking only languages
    /// the target already speaks produces exactly the
    /// drafts `merge_unit_into_new_draft` produces.
    /// Returns the created versions (drafts and absorbed
    /// versions together, in source-line order), the
    /// renditions the absorb route had to create (the
    /// undo needs them: a created rendition is the
    /// absorbed version's home, and it goes only with
    /// the undo that empties it) and the reference
    /// rebinds the absorb route performed: references
    /// pinned to an absorbed version — index entries,
    /// saved-assembly entries, non-live showroom pins —
    /// are re-pointed at the born row in the surviving
    /// module BEFORE the source dissolves (a formalized
    /// line's references ride the same migration: its
    /// landing is published at birth, so there is
    /// nothing to wait for and no provisional mark is
    /// ever written for it) (user model
    /// ruling 2026-12-03: a reference releases the
    /// dissolved module and re-binds to the survivor
    /// explicitly; it never dangles and never merely
    /// falls back at resolution time). The draft route's
    /// landing is an unpublished draft, which no
    /// reference may be re-pinned to — so its references
    /// are re-anchored instead, in the same pass: an
    /// entry on a draft-routed line follows the surviving
    /// module's newest published version of its line at
    /// once, marked with the draft it waits for, and the
    /// draft's formalization re-pins it (user ruling
    /// 2026-12-03, option A as refined at 18:04; see
    /// `migrate_draft_route_refs`). Both migrations ride
    /// the one `MergeRebinds` return, folded by
    /// `coalesce_rebinds`.
    pub fn merge_unit_dual_route(
        &self,
        target_id: &str,
        source_id: &str,
        author: &str,
    ) -> SResult<(Vec<VersionRec>, Vec<RenditionRec>, MergeRebinds)> {
        if target_id == source_id {
            return Err("不能把内容块并入它自己".into());
        }
        // --- source: EVERY line's candidate — each
        // rendition's latest version, then its unnumbered
        // working draft — validated and assembled here,
        // before any birth, exactly as in
        // `merge_unit_into_new_draft`. The routing adds
        // only what it reads: the candidate's own status,
        // its parsed number and its rendition's form.
        let src_unit = self.get_unit(source_id)?;
        let src_rends = self.list_renditions(&src_unit.id)?;
        // Every version id the source owns: the provisional
        // sweep's dead set (a mark naming any of them names
        // a draft this dissolve kills).
        let mut dead_drafts: HashSet<String> = HashSet::new();
        for rend in &src_rends {
            for ver in self.list_versions(&rend.id)? {
                dead_drafts.insert(ver.id);
            }
        }
        // One routing candidate: a source version plus
        // everything either route's birth needs.
        struct DualLine {
            pages: Vec<PageInfo>,
            texts: Vec<String>,
            scripts: Vec<String>,
            frag_bytes: Vec<u8>,
            lang: String,
            status: String,
            semver: Option<SemVer>,
            form: String,
            working: bool,
            version_id: String,
            rendition_id: String,
        }
        let mut lines: Vec<DualLine> = Vec::new();
        for rend in &src_rends {
            for (ver, working) in [
                self.latest_version(&rend.id)?.map(|v| (v, false)),
                self.working_version(&rend.id)?.map(|v| (v, true)),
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
                // Build the fragment from the source
                // version's own page packages (the
                // merge's assembly discipline, the
                // source's packages alone).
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
                // The line's language: the source
                // version's own resolved language (the
                // binding_lang_of precedence — the
                // version's stamp, its rendition's birth
                // language behind an empty stamp, Chinese
                // last).
                let lang = self.binding_lang_of(&ver.id);
                lines.push(DualLine {
                    pages: ver.pages.clone(),
                    texts,
                    scripts,
                    frag_bytes,
                    lang,
                    status: ver.status.clone(),
                    semver: SemVer::parse(&ver.semver).ok(),
                    form: rend.form.clone(),
                    working,
                    version_id: ver.id.clone(),
                    rendition_id: rend.id.clone(),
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
        // --- target: the lead rendition (the draft
        // route's landing, the merge's own resolution) and
        // the language set the routing judges against —
        // the effective language of every SURVIVING
        // target version (normal / draft / working:
        // recalled and rejected rows are closed business
        // and do not hold their language against a
        // newcomer line).
        let tgt_unit = self.get_unit(target_id)?;
        let tgt_rends = self.list_renditions(&tgt_unit.id)?;
        let tgt_rend = tgt_rends.first().ok_or("目标内容块暂无版本")?;
        let mut tgt_langs: HashSet<String> = HashSet::new();
        for rend in &tgt_rends {
            for ver in self.list_versions(&rend.id)? {
                if matches!(ver.status.as_str(), "normal" | "draft" | "working") {
                    tgt_langs.insert(self.binding_lang_of(&ver.id));
                }
            }
        }
        // The binding same-number anchor for a formalized
        // foreign draft line (user ruling 2026-12-03
        // 18:51): the number the target's counterpart
        // published version carries — the lead rendition's
        // newest published version first (the lead is this
        // route's own anchor rendition: the draft route
        // lands there), else the highest published number
        // anywhere in the target. None when the target
        // holds no published version at all: the
        // formalized birth then numbers by the standing
        // publish rule in its own rendition (at the birth
        // below).
        let counterpart_num: Option<SemVer> = {
            let lead_num = self
                .list_versions(&tgt_rend.id)?
                .iter()
                .filter(|v| v.status == "normal")
                .filter_map(|v| SemVer::parse(&v.semver).ok())
                .next();
            match lead_num {
                Some(n) => Some(n),
                None => {
                    let mut best: Option<SemVer> = None;
                    for rend in &tgt_rends {
                        for ver in self.list_versions(&rend.id)? {
                            if ver.status == "normal" {
                                if let Ok(sv) = SemVer::parse(&ver.semver) {
                                    best = Some(match best {
                                        Some(b) if b >= sv => b,
                                        _ => sv,
                                    });
                                }
                            }
                        }
                    }
                    best
                }
            }
        };
        // The renditions the target already owns: the
        // absorb route reports only the ones IT creates.
        let mut known_rends: HashSet<String> = tgt_rends.iter().map(|r| r.id.clone()).collect();
        // The mutation segment runs under one transaction
        // guard (the `split_out_language_line` pattern), for
        // the same reason as in `merge_unit_page_into`: both
        // routes' births, both reference migrations and the
        // dissolve commit or roll back as one, so a failure
        // mid-gesture leaves neither route half-landed and
        // owes no undo record.
        let tx = if self.conn.is_autocommit() {
            Some(self.conn.unchecked_transaction().map_err(db_err)?)
        } else {
            None
        };
        let outcome = (|| -> SResult<(Vec<VersionRec>, Vec<RenditionRec>, MergeRebinds)> {
        // --- births, in source-line order, the routes
        // side by side inside the one gesture.
        let draft_note = format!("由《{}》拖入新建的草稿", src_unit.name);
        let absorb_note = format!("由《{}》拖入并入的正式版本", src_unit.name);
        let mut created: Vec<VersionRec> = Vec::with_capacity(lines.len());
        let mut created_rends: Vec<RenditionRec> = Vec::new();
        // The absorb route's landings, for the reference
        // migration below: (source rendition, source
        // version, born version) per absorbed line — and
        // per formalized line, whose published landing
        // takes the same migration.
        let mut absorbed: Vec<(String, String, VersionRec)> = Vec::new();
        // The draft route's landings, for its reference
        // re-anchor below: (source rendition, language,
        // born draft) — the FIRST draft per (rendition,
        // language) only: a rendition's latest version
        // precedes its working draft in `lines`, so the
        // published line's draft is the one entries wait
        // for when both exist. The follow-anchor rendition
        // is resolved after every birth, below.
        let mut draft_landings: Vec<(String, String, String)> = Vec::new();
        for line in &lines {
            // The routing judgment: a line whose language
            // the target does not speak is born whole as a
            // NORMAL version of the target's (form,
            // language) rendition — the absorb route,
            // whether the line arrives published or not. A
            // PUBLISHED such line keeps its own number; an
            // UNPUBLISHED such line (a working draft, a
            // parked draft heading its line) is formalized
            // by the drag (user ruling 2026-12-03 18:51,
            // option B — this route aligned with the #31
            // in-page paths, whose involved drafts
            // formalize in place) and numbers through the
            // binding same-number channel at the birth
            // below. Everything else — a colliding
            // language, in any state — takes the draft
            // route: unpublished work in a language the
            // target already speaks is never formalized by
            // being dragged (the 16:26 ruling, standing for
            // the colliding side).
            let foreign = !tgt_langs.contains(&line.lang);
            let formalize =
                foreign && matches!(line.status.as_str(), "draft" | "working");
            let absorb_num = if foreign && !line.working && line.status == "normal" {
                line.semver
            } else {
                None
            };
            if absorb_num.is_none() && !formalize {
                // --- draft route: the merge's birth,
                // verbatim (lead rendition, unnumbered,
                // the source line's language restamped).
                let basis_revision = match self.latest_version(&tgt_rend.id)? {
                    Some(head) => head.basis_revision,
                    None => tgt_unit.current_revision,
                };
                let draft = self.insert_draft_from_pages(
                    &tgt_rend.id,
                    basis_revision,
                    author,
                    &draft_note,
                    &line.pages,
                    &line.texts,
                    &line.scripts,
                    &line.frag_bytes,
                )?;
                let draft = self.stamp_merged_draft_lang(&draft, &line.lang)?;
                if !draft_landings
                    .iter()
                    .any(|(r, l, _)| r == &line.rendition_id && l == &line.lang)
                {
                    draft_landings.push((
                        line.rendition_id.clone(),
                        line.lang.clone(),
                        draft.id.clone(),
                    ));
                }
                created.push(draft);
                continue;
            }
            // --- absorb route (a published foreign line)
            // and formalize route (an unpublished foreign
            // line, formalized by the drag — user ruling
            // 2026-12-03 18:51): the line's pages are born
            // whole as a NORMAL version of the target's
            // (form, language) rendition. The birth stamps
            // the rendition's birth language; the merge's
            // restamp then puts the source line's own
            // language on the row, exactly as the draft
            // route's rows are restamped.
            let rend = self.get_or_create_rendition(target_id, &line.form, &line.lang)?;
            if known_rends.insert(rend.id.clone()) {
                created_rends.push(rend.clone());
            }
            let basis_revision = match self.latest_version(&rend.id)? {
                Some(head) => head.basis_revision,
                None => tgt_unit.current_revision,
            };
            // The birth's starting number: an absorbed
            // line's own number, verbatim; a formalized
            // line's number through the binding
            // same-number channel — the target
            // counterpart's published number
            // (`counterpart_num`, computed before the
            // births) borrowed first, and behind it the
            // standing publish numbering rule in the
            // birth rendition itself (publish_number's
            // bump mode: the rendition's head normal
            // number, else its highest numbered
            // non-working row, else 0.0.0, bumped one
            // minor). From either start, ONE deviation
            // (the absorb route's own): a number a row
            // outside the surviving set already holds in
            // this rendition (a recalled line's leftover,
            // say — or the rendition's own absorbed head
            // when a formalized working draft follows it
            // into the same rendition) is skipped along
            // the bump chain until a free number is
            // found. The version is still born published
            // with a number of its own, never demoted to
            // a draft over a numbering collision.
            let mut num = match (absorb_num, counterpart_num) {
                (Some(n), _) => n,
                (None, Some(n)) => n,
                (None, None) => {
                    let versions = self.list_versions(&rend.id)?;
                    let base = versions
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
                    base.bumped(crate::semver::Increment::Minor)
                }
            };
            let mut guard = 0;
            while self.check_semver_free(&rend.id, num, None).is_err() {
                num = num.bumped(crate::semver::Increment::Minor);
                guard += 1;
                if guard > 10000 {
                    return Err("版本号分配失败".into());
                }
            }
            let born = self.insert_version_from_pages(
                &rend.id,
                num,
                basis_revision,
                author,
                &absorb_note,
                "normal",
                &line.pages,
                &line.texts,
                &line.scripts,
                Some(&line.frag_bytes),
            )?;
            let born = self.stamp_merged_draft_lang(&born, &line.lang)?;
            absorbed.push((
                line.rendition_id.clone(),
                line.version_id.clone(),
                born.clone(),
            ));
            created.push(born);
        }
        // --- rebind references pinned to the absorbed
        // versions onto their born rows in the target,
        // BEFORE the source dissolves (user model ruling
        // 2026-12-03): an index entry, a saved-assembly
        // entry or a non-live showroom pin that named a
        // source version must release the dissolved
        // module and re-bind to the survivor explicitly —
        // after the dissolve there would be nothing left
        // to migrate, only dangling references resolving
        // to nothing.
        let absorb_rebinds = self.migrate_absorbed_refs(&absorbed, target_id, author)?;
        // --- the draft route's references, in the same
        // pre-dissolve window: entries on draft-routed
        // lines follow the surviving module at once,
        // marked with the draft they wait for (see
        // `migrate_draft_route_refs`). The two passes'
        // images fold into the one return image.
        let mut draft_moves: Vec<DraftRefMove> = Vec::with_capacity(draft_landings.len());
        for (src_rendition_id, lang, draft_id) in draft_landings {
            let target_rendition_id = self.follow_anchor_rendition(target_id, &lang)?;
            draft_moves.push(DraftRefMove {
                src_rendition_id,
                lang,
                target_rendition_id,
                draft_id,
            });
        }
        let draft_rebinds =
            self.migrate_draft_route_refs(&draft_moves, &dead_drafts, target_id, author)?;
        let rebinds = Self::coalesce_rebinds(absorb_rebinds, draft_rebinds);
        // --- dissolve the source (its page entities stay) ---
        self.delete_unit_permanent(source_id)?;
        Ok((created, created_rends, rebinds))
        })();
        match (outcome, tx) {
            (Ok(v), Some(tx)) => {
                tx.commit().map_err(db_err)?;
                Ok(v)
            }
            (Ok(v), None) => Ok(v),
            (Err(e), _) => Err(e),
        }
    }

    /// The absorb route's reference migration: re-point
    /// every reference pinned to an absorbed source
    /// version at the version born for it in the target.
    /// Three reference kinds, one mapping rule (see
    /// `rebind_entry_for_absorb` for the entry form):
    ///
    /// - index entries, on EVERY branch head of every
    ///   index: a branch whose head entries change gets
    ///   ONE new commit carrying all its migrated entries
    ///   (the index's own write discipline — history is
    ///   never rewritten, the head moves forward);
    /// - saved-assembly entries (one JSON column, rewritten
    ///   in place);
    /// - showroom pins naming an absorbed version, except
    ///   a LIVE item's (a live pin refused the merge up
    ///   front, so none can exist here; the state check is
    ///   belt-and-braces).
    ///
    /// Entries pinned to a NON-candidate version of an
    /// absorbed line (an older version of the line — the
    /// merge carries only the line's head) have no born
    /// counterpart and are NOT migrated; entries on lines
    /// that took the draft route are not migrated either
    /// (the draft route's landing is unpublished). Both
    /// are standing gaps recorded in this line's audit,
    /// not silent choices.
    fn migrate_absorbed_refs(
        &self,
        absorbed: &[(String, String, VersionRec)],
        target_id: &str,
        author: &str,
    ) -> SResult<MergeRebinds> {
        let mut out = MergeRebinds::default();
        if absorbed.is_empty() {
            return Ok(out);
        }
        // Index entries: every branch head of every index.
        let indexes = self.list_indexes(None)?;
        for index in &indexes {
            for branch in self.list_branches(&index.id)? {
                let Some(head_id) = self.branch_head(&index.id, &branch)? else {
                    continue;
                };
                let head = self.get_commit(&head_id)?;
                let mut entries = head.entries.clone();
                let mut hits: Vec<(usize, IndexEntry, IndexEntry)> = Vec::new();
                for (pos, entry) in entries.iter().enumerate() {
                    if let Some(new_entry) =
                        Self::rebind_entry_for_absorb(
                            entry,
                            absorbed,
                            target_id,
                            &self.entry_anchor_lang(entry),
                        )
                    {
                        hits.push((pos, entry.clone(), new_entry));
                    }
                }
                if hits.is_empty() {
                    continue;
                }
                for (pos, _, new_entry) in &hits {
                    entries[*pos] = new_entry.clone();
                }
                let commit = self.create_commit(
                    &index.id,
                    &branch,
                    author,
                    "模块并入改绑：条目改指存活模块",
                    entries,
                )?;
                // Record the entries as COMMITTED (the
                // commit path may have stamped a language
                // onto an unstamped entry): the undo
                // compares against what the head now holds.
                for (pos, old_entry, _) in hits {
                    out.index_entries.push(IndexEntryRebind {
                        index_id: index.id.clone(),
                        branch: branch.clone(),
                        old_head: head_id.clone(),
                        new_commit: commit.id.clone(),
                        position: pos,
                        old_entry,
                        new_entry: commit.entries[pos].clone(),
                    });
                }
            }
        }
        // Saved assemblies: the same entry rule over the
        // one JSON column, rewritten in place when any
        // entry moves.
        let asm_rows: Vec<(String, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id, entries_json FROM assemblies")
                .map_err(db_err)?;
            let mapped = stmt
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(db_err)?;
            mapped.collect::<Result<Vec<_>, _>>().map_err(db_err)?
        };
        for (asm_id, entries_json) in &asm_rows {
            let mut entries: Vec<IndexEntry> =
                serde_json::from_str(entries_json).unwrap_or_default();
            let mut hits: Vec<(usize, IndexEntry, IndexEntry)> = Vec::new();
            for (pos, entry) in entries.iter().enumerate() {
                if let Some(new_entry) = Self::rebind_entry_for_absorb(
                    entry,
                    absorbed,
                    target_id,
                    &self.entry_anchor_lang(entry),
                ) {
                    hits.push((pos, entry.clone(), new_entry));
                }
            }
            if hits.is_empty() {
                continue;
            }
            for (pos, _, new_entry) in &hits {
                entries[*pos] = new_entry.clone();
            }
            self.conn
                .execute(
                    "UPDATE assemblies SET entries_json=?2 WHERE id=?1",
                    params![asm_id, serde_json::to_string(&entries).unwrap_or_default()],
                )
                .map_err(db_err)?;
            for (pos, old_entry, new_entry) in hits {
                out.assembly_entries.push(AssemblyEntryRebind {
                    assembly_id: asm_id.clone(),
                    position: pos,
                    old_entry,
                    new_entry,
                });
            }
        }
        // Showroom pins naming an absorbed version.
        for (_, src_ver_id, born) in absorbed {
            let pin_rows: Vec<(String, i64, String)> = {
                let mut stmt = self
                    .conn
                    .prepare(
                        "SELECT p.showroom_id, p.pos, s.state FROM showroom_pins p \
                         JOIN showroom s ON s.id = p.showroom_id WHERE p.version_id = ?1",
                    )
                    .map_err(db_err)?;
                let mapped = stmt
                    .query_map(params![src_ver_id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    })
                    .map_err(db_err)?;
                mapped.collect::<Result<Vec<_>, _>>().map_err(db_err)?
            };
            for (showroom_id, pos, state) in pin_rows {
                if state == "live" {
                    // A live pin refuses the merge up
                    // front; one reaching here is not this
                    // gesture's to move.
                    continue;
                }
                let n = self
                    .conn
                    .execute(
                        "UPDATE showroom_pins SET version_id=?3 \
                         WHERE showroom_id=?1 AND pos=?2 AND version_id=?4",
                        params![showroom_id, pos, born.id, src_ver_id],
                    )
                    .map_err(db_err)?;
                if n == 1 {
                    out.showroom_pins.push(ShowroomPinRebind {
                        showroom_id,
                        pos,
                        old_version_id: src_ver_id.clone(),
                        new_version_id: born.id.clone(),
                    });
                }
            }
        }
        Ok(out)
    }

    /// The entry form of the absorb rebind: an entry
    /// standing on an absorbed line's rendition moves to
    /// the born version's home — the surviving module and
    /// its (form, language) rendition. A Locked entry
    /// pinned to the absorbed version itself re-pins to
    /// the born row (same pages, same position: the born
    /// version's page sequence is the source's verbatim,
    /// so excerpt slots and page positions carry over
    /// unchanged) and its substitution anchor follows the
    /// born row's number (the number the absorb kept, or
    /// the bumped one when the kept number was taken).
    /// A follow-latest entry re-points at the born row's
    /// rendition — it follows the line, and the line's
    /// home is the target now. Anything else (another
    /// line's entry, a Locked entry pinned to a
    /// non-candidate version of the line) does not move.
    ///
    /// One source rendition can land TWO lines in one
    /// gesture (its published head absorbed beside its
    /// formalized working draft, possibly of different
    /// languages), so the rendition may name several
    /// landings here: a Locked entry follows the landing
    /// born for ITS pinned version exactly, and a
    /// follow-latest entry prefers the landing of its
    /// own anchor language, falling back to the
    /// rendition's first landing.
    fn rebind_entry_for_absorb(
        entry: &IndexEntry,
        absorbed: &[(String, String, VersionRec)],
        target_id: &str,
        anchor_lang: &str,
    ) -> Option<IndexEntry> {
        let landings: Vec<&(String, String, VersionRec)> = absorbed
            .iter()
            .filter(|(rend_id, _, _)| rend_id == &entry.rendition_id.0)
            .collect();
        if landings.is_empty() {
            return None;
        }
        let born = match &entry.policy {
            crate::model::EntryPolicy::FollowLatest => landings
                .iter()
                .find(|(_, _, b)| !anchor_lang.is_empty() && b.lang == anchor_lang)
                .map(|t| t.2.clone())
                .unwrap_or_else(|| landings[0].2.clone()),
            crate::model::EntryPolicy::Locked { version_id } => landings
                .iter()
                .find(|(_, ver_id, _)| ver_id == &version_id.0)
                .map(|t| t.2.clone())?,
        };
        let mut next = entry.clone();
        next.unit_id = crate::model::Id(target_id.to_string());
        next.rendition_id = crate::model::Id(born.rendition_id.clone());
        match &entry.policy {
            crate::model::EntryPolicy::FollowLatest => Some(next),
            crate::model::EntryPolicy::Locked { .. } => {
                next.policy = crate::model::EntryPolicy::Locked {
                    version_id: crate::model::Id(born.id.clone()),
                };
                next.locked_semver = Some(born.semver.clone());
                Some(next)
            }
        }
    }

    /// The language line an entry resolves against: its own
    /// stamp when it carries one; behind an empty stamp, a
    /// locked entry anchors on its pinned version's language
    /// and a follow-latest entry on its rendition's birth
    /// language — the resolution layer's own precedence
    /// (`resolve_entry_version` / `stamp_entry_lang`), read
    /// here BEFORE the merge dissolves the versions it reads.
    fn entry_anchor_lang(&self, entry: &IndexEntry) -> String {
        let stamped = crate::store::lang_code_of(&entry.lang);
        if !stamped.is_empty() {
            return stamped;
        }
        match &entry.policy {
            crate::model::EntryPolicy::Locked { version_id } => {
                self.binding_lang_of(&version_id.0)
            }
            crate::model::EntryPolicy::FollowLatest => {
                self.entry_line_lang(&entry.rendition_id.0)
            }
        }
    }

    /// The rendition a re-anchored entry follows in the
    /// surviving module while it waits: the rendition holding
    /// that module's newest published version OF THE ENTRY'S
    /// LANGUAGE — the lead rendition first when it speaks the
    /// language (the common case: the line the draft was born
    /// into), else the first rendition that does, else the
    /// lead rendition itself (nothing of the language is
    /// published yet; follow-latest resolves to nothing until
    /// the waited draft — or another version of the line —
    /// is published, exactly as an unpublished line resolves
    /// today).
    fn follow_anchor_rendition(&self, target_id: &str, lang: &str) -> SResult<String> {
        let rends = self.list_renditions(target_id)?;
        let lead = rends
            .first()
            .map(|r| r.id.clone())
            .ok_or("目标内容块暂无版本")?;
        let mut first_speaking: Option<String> = None;
        for rend in &rends {
            let speaks = self
                .list_versions(&rend.id)?
                .iter()
                .any(|v| v.status == "normal" && self.binding_lang_of(&v.id) == lang);
            if !speaks {
                continue;
            }
            if rend.id == lead {
                return Ok(lead);
            }
            if first_speaking.is_none() {
                first_speaking = Some(rend.id.clone());
            }
        }
        Ok(first_speaking.unwrap_or(lead))
    }

    /// The entry form of the draft-route re-anchor (user
    /// ruling 2026-12-03, option A as refined at 18:04): an
    /// entry whose anchor line took the draft route cannot be
    /// re-pinned — the landing is an unnumbered draft — so it
    /// is re-anchored to FOLLOW the surviving module's newest
    /// published version of its language line at once (never
    /// left dangling on the dissolved module), and marked
    /// with the draft it waits for; formalizing that draft
    /// re-pins the entry to the formalized version and
    /// removes the mark (see `settle_provisional_entry`).
    /// An entry already carrying a mark for a draft the
    /// SOURCE is dissolving (a chained merge: the module it
    /// followed is itself being merged away) has the stale
    /// mark removed when no move of this merge claims it —
    /// the draft it waited for is gone, so it simply keeps
    /// following whatever its anchor now resolves to.
    fn provisional_entry_for(
        &self,
        entry: &IndexEntry,
        moves: &[DraftRefMove],
        dead_drafts: &HashSet<String>,
        target_id: &str,
    ) -> Option<IndexEntry> {
        if let Some(mv) = moves.iter().find(|m| {
            m.src_rendition_id == entry.rendition_id.0
                && m.lang == self.entry_anchor_lang(entry)
        }) {
            let mut next = entry.clone();
            next.unit_id = crate::model::Id(target_id.to_string());
            next.rendition_id = crate::model::Id(mv.target_rendition_id.clone());
            next.policy = crate::model::EntryPolicy::FollowLatest;
            next.lang = mv.lang.clone();
            next.locked_semver = None;
            next.provisional = Some(crate::model::ProvisionalWait {
                unit_id: crate::model::Id(target_id.to_string()),
                draft_id: crate::model::Id(mv.draft_id.clone()),
            });
            return Some(next);
        }
        if let Some(wait) = &entry.provisional {
            if dead_drafts.contains(&wait.draft_id.0) {
                let mut next = entry.clone();
                next.provisional = None;
                return Some(next);
            }
        }
        None
    }

    /// The draft route's reference migration: re-anchor
    /// every entry standing on a draft-routed source line to
    /// follow the surviving module, marked with the draft it
    /// waits for — run BEFORE the source dissolves, in the
    /// same pass discipline as `migrate_absorbed_refs` (one
    /// new commit per affected branch head, history never
    /// rewritten; assemblies rewritten in place), and
    /// returning the same `MergeRebinds` image so the merge's
    /// composite undo rolls the migration back with the
    /// merge. `dead_drafts` is every version id the source
    /// owns: a mark naming any of them names a draft this
    /// dissolve kills, and the sweep in
    /// `provisional_entry_for` clears such marks wherever no
    /// move claims the entry.
    fn migrate_draft_route_refs(
        &self,
        moves: &[DraftRefMove],
        dead_drafts: &HashSet<String>,
        target_id: &str,
        author: &str,
    ) -> SResult<MergeRebinds> {
        let mut out = MergeRebinds::default();
        if moves.is_empty() && dead_drafts.is_empty() {
            return Ok(out);
        }
        let indexes = self.list_indexes(None)?;
        for index in &indexes {
            for branch in self.list_branches(&index.id)? {
                let Some(head_id) = self.branch_head(&index.id, &branch)? else {
                    continue;
                };
                let head = self.get_commit(&head_id)?;
                let mut entries = head.entries.clone();
                let mut hits: Vec<(usize, IndexEntry, IndexEntry)> = Vec::new();
                for (pos, entry) in entries.iter().enumerate() {
                    if let Some(new_entry) =
                        self.provisional_entry_for(entry, moves, dead_drafts, target_id)
                    {
                        hits.push((pos, entry.clone(), new_entry));
                    }
                }
                if hits.is_empty() {
                    continue;
                }
                for (pos, _, new_entry) in &hits {
                    entries[*pos] = new_entry.clone();
                }
                let commit = self.create_commit(
                    &index.id,
                    &branch,
                    author,
                    "模块合并改绑：条目暂代跟随存活模块",
                    entries,
                )?;
                for (pos, old_entry, _) in hits {
                    out.index_entries.push(IndexEntryRebind {
                        index_id: index.id.clone(),
                        branch: branch.clone(),
                        old_head: head_id.clone(),
                        new_commit: commit.id.clone(),
                        position: pos,
                        old_entry,
                        new_entry: commit.entries[pos].clone(),
                    });
                }
            }
        }
        let asm_rows: Vec<(String, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id, entries_json FROM assemblies")
                .map_err(db_err)?;
            let mapped = stmt
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(db_err)?;
            mapped.collect::<Result<Vec<_>, _>>().map_err(db_err)?
        };
        for (asm_id, entries_json) in &asm_rows {
            let mut entries: Vec<IndexEntry> =
                serde_json::from_str(entries_json).unwrap_or_default();
            let mut hits: Vec<(usize, IndexEntry, IndexEntry)> = Vec::new();
            for (pos, entry) in entries.iter().enumerate() {
                if let Some(new_entry) =
                    self.provisional_entry_for(entry, moves, dead_drafts, target_id)
                {
                    hits.push((pos, entry.clone(), new_entry));
                }
            }
            if hits.is_empty() {
                continue;
            }
            for (pos, _, new_entry) in &hits {
                entries[*pos] = new_entry.clone();
            }
            self.conn
                .execute(
                    "UPDATE assemblies SET entries_json=?2 WHERE id=?1",
                    params![asm_id, serde_json::to_string(&entries).unwrap_or_default()],
                )
                .map_err(db_err)?;
            for (pos, old_entry, new_entry) in hits {
                out.assembly_entries.push(AssemblyEntryRebind {
                    assembly_id: asm_id.clone(),
                    position: pos,
                    old_entry,
                    new_entry,
                });
            }
        }
        Ok(out)
    }

    /// Fold two rebind images of ONE merge into one (the
    /// dual-route merge runs the absorb pass and the draft
    /// pass back to back, and a branch both passes touched
    /// carries a two-commit chain): index records of one
    /// branch are normalized to the chain's ends (the undo /
    /// redo moves a head between exactly those two commits;
    /// the intermediate commit stays in history, unreferenced
    /// after an undo, exactly like a single migration commit
    /// does), and assembly records chained on one position
    /// (first pass's after-image is the second pass's
    /// before-image) merge into a single record — dropped
    /// when the chain nets out to no change.
    fn coalesce_rebinds(first: MergeRebinds, second: MergeRebinds) -> MergeRebinds {
        let mut out = first;
        // Index records: per (index, branch), the chain start
        // is the old_head no record in the group names as its
        // new_commit; the chain end is the new_commit no
        // record names as its old_head.
        let mut groups: Vec<(String, String)> = Vec::new();
        for rec in out
            .index_entries
            .iter()
            .chain(second.index_entries.iter())
        {
            let key = (rec.index_id.clone(), rec.branch.clone());
            if !groups.contains(&key) {
                groups.push(key);
            }
        }
        let mut index_entries: Vec<IndexEntryRebind> = Vec::new();
        for (index_id, branch) in &groups {
            let mut recs: Vec<IndexEntryRebind> = out
                .index_entries
                .iter()
                .chain(second.index_entries.iter())
                .filter(|r| &r.index_id == index_id && &r.branch == branch)
                .cloned()
                .collect();
            let start = recs
                .iter()
                .find(|r| !recs.iter().any(|o| o.new_commit == r.old_head))
                .map(|r| r.old_head.clone());
            let end = recs
                .iter()
                .find(|r| !recs.iter().any(|o| o.old_head == r.new_commit))
                .map(|r| r.new_commit.clone());
            if let (Some(start), Some(end)) = (start, end) {
                for rec in &mut recs {
                    rec.old_head = start.clone();
                    rec.new_commit = end.clone();
                }
            }
            index_entries.extend(recs);
        }
        out.index_entries = index_entries;
        // Assembly records: fold chains per (assembly,
        // position) in pass order.
        let mut assembly_entries: Vec<AssemblyEntryRebind> = out.assembly_entries;
        for rec in second.assembly_entries {
            match assembly_entries.iter_mut().find(|r| {
                r.assembly_id == rec.assembly_id && r.position == rec.position
            }) {
                Some(existing) => {
                    existing.new_entry = rec.new_entry;
                }
                None => assembly_entries.push(rec),
            }
        }
        out.assembly_entries = assembly_entries
            .into_iter()
            .filter(|r| r.old_entry != r.new_entry)
            .collect();
        out.showroom_pins.extend(second.showroom_pins);
        out
    }

    /// The settle half of the provisional caliber: a draft
    /// the entries were waiting for has FORMALIZED (in place
    /// — the row itself turned normal and took its number),
    /// so every entry marked as waiting for it is re-pinned
    /// to the formalized version (locked, the number it was
    /// just given) and the mark comes off. Called from every
    /// formalize path (`publish_draft`,
    /// `publish_working_draft`, `insert_working_at`, and the
    /// generic status / restore transitions into normal) —
    /// an entry whose mark names another draft, or whose
    /// module no longer matches the draft's module (the entry
    /// was re-anchored elsewhere while it waited), is not
    /// this formalization's to settle. Index writes follow
    /// the standing discipline: one new commit per affected
    /// branch head; assemblies are rewritten in place.
    /// Best-effort by design: the formalize itself has
    /// already landed when this runs, so a failure here is
    /// reported but never unpublishes the version. Since
    /// audit F4 (2026-12-04) a failure is also never just
    /// swallowed: the formalize call sites go through
    /// `settle_provisional_best_effort`, which parks the
    /// version id in the settings todo below, and this
    /// entry first retries whatever the todo still holds —
    /// the scan is idempotent, so a retry can only finish
    /// what an earlier failure left half-done.
    pub(crate) fn settle_provisional_on_formalize(
        &self,
        formalized: &VersionRec,
        author: &str,
    ) -> SResult<()> {
        let _ = self.drain_pending_provisional_settles(author, Some(&formalized.id));
        self.settle_provisional_scan(formalized, author)
    }

    /// The formalize call sites' settle seat (audit F4):
    /// run the settle, and on failure leave a trace —
    /// a log line plus the version id parked in the
    /// settings todo (`provisional_settle_pending`) for
    /// the retry drains (the next formalize, Store::open,
    /// or an explicit `retry_pending_provisional_settles`
    /// call). Never fails the caller: the formalize has
    /// landed, and unpublishing over a settle is not on
    /// the table (user ruling 2026-12-03's best-effort
    /// posture, now with a memory).
    pub(crate) fn settle_provisional_best_effort(
        &self,
        formalized: &VersionRec,
        author: &str,
    ) {
        if let Err(e) = self.settle_provisional_on_formalize(formalized, author) {
            eprintln!(
                "provisional settle failed for version {} (parked for retry): {e}",
                formalized.id
            );
            let _ = self.note_pending_provisional_settle(&formalized.id);
        }
    }

    /// The explicit retry entry for parked settles (audit
    /// F4): settle every todo id whose version now stands
    /// published; ids that cannot be settled yet stay
    /// parked (a version read error is indistinguishable
    /// from a transient failure, so nothing is silently
    /// forgotten). Returns how many settles completed.
    /// Store::open calls this best-effort; any caller may
    /// call it any time (the scan is idempotent).
    pub fn retry_pending_provisional_settles(&self, author: &str) -> SResult<usize> {
        self.drain_pending_provisional_settles(author, None)
    }

    /// One drain pass over the parked settle todo: settle
    /// each parked version that currently stands normal,
    /// keep the rest parked (a recalled version may
    /// formalize again; an unreadable one is retried on a
    /// later pass). `except` skips one id — the version a
    /// caller is about to settle itself, so it is not
    /// scanned twice in one call.
    fn drain_pending_provisional_settles(
        &self,
        author: &str,
        except: Option<&str>,
    ) -> SResult<usize> {
        let ids = self.pending_provisional_settle_ids()?;
        if ids.is_empty() {
            return Ok(0);
        }
        let mut settled = 0usize;
        let mut remaining: Vec<String> = Vec::new();
        for id in &ids {
            if except == Some(id.as_str()) {
                remaining.push(id.clone());
                continue;
            }
            match self.get_version(id) {
                Ok(v) if v.status == "normal" => {
                    match self.settle_provisional_scan(&v, author) {
                        Ok(()) => settled += 1,
                        Err(_) => remaining.push(id.clone()),
                    }
                }
                _ => remaining.push(id.clone()),
            }
        }
        if remaining.len() != ids.len() {
            self.store_pending_provisional_settle_ids(&remaining)?;
        }
        Ok(settled)
    }

    /// Park one version id in the settle todo (deduped).
    fn note_pending_provisional_settle(&self, version_id: &str) -> SResult<()> {
        let mut ids = self.pending_provisional_settle_ids()?;
        if ids.iter().any(|i| i == version_id) {
            return Ok(());
        }
        ids.push(version_id.to_string());
        self.store_pending_provisional_settle_ids(&ids)
    }

    /// The parked settle todo: version ids whose
    /// formalize-time settle failed and awaits a retry.
    /// Stored as a JSON list under one settings key; a
    /// corrupt value reads as an empty todo (the marks it
    /// named stay visible on the entries themselves, and
    /// the next failed settle re-parks its id).
    fn pending_provisional_settle_ids(&self) -> SResult<Vec<String>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key='provisional_settle_pending'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }

    fn store_pending_provisional_settle_ids(&self, ids: &[String]) -> SResult<()> {
        if ids.is_empty() {
            self.conn
                .execute(
                    "DELETE FROM settings WHERE key='provisional_settle_pending'",
                    [],
                )
                .map_err(db_err)?;
        } else {
            self.conn
                .execute(
                    "INSERT INTO settings(key, value) VALUES('provisional_settle_pending', ?1) \
                     ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    params![serde_json::to_string(ids).unwrap_or_default()],
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// The settle scan itself (see
    /// `settle_provisional_on_formalize` for the caliber):
    /// re-pin every entry waiting for `formalized` to it.
    fn settle_provisional_scan(
        &self,
        formalized: &VersionRec,
        author: &str,
    ) -> SResult<()> {
        let rend = self.get_rendition(&formalized.rendition_id)?;
        self.rewrite_provisional_entries(author, "草稿转正改钉：条目改钉转正版本", |entry| {
            let wait = entry.provisional.as_ref()?;
            if wait.draft_id.0 != formalized.id
                || wait.unit_id.0 != rend.unit_id
                || entry.unit_id.0 != rend.unit_id
            {
                return None;
            }
            let mut next = entry.clone();
            next.rendition_id = crate::model::Id(formalized.rendition_id.clone());
            next.policy = crate::model::EntryPolicy::Locked {
                version_id: crate::model::Id(formalized.id.clone()),
            };
            next.locked_semver = Some(formalized.semver.clone());
            next.provisional = None;
            Some(next)
        })
    }

    /// The deletion half of the provisional caliber: the
    /// draft an entry was waiting for is GONE (deleted
    /// outright, or purged from the trash) without ever
    /// formalizing — the entry keeps following the surviving
    /// module's newest published version, and the mark comes
    /// off: there is nothing left to wait for. Called from
    /// the version hard-delete funnels (`delete_version`,
    /// `trash_purge`); a draft merely sitting in the trash
    /// still exists, so its entries keep waiting until the
    /// purge. Best-effort like the settle: the deletion has
    /// already landed when this runs.
    pub(crate) fn unmark_provisional_on_draft_gone(
        &self,
        draft_id: &str,
        author: &str,
    ) -> SResult<()> {
        self.rewrite_provisional_entries(author, "草稿已删：条目暂代标记解除", |entry| {
            let wait = entry.provisional.as_ref()?;
            if wait.draft_id.0 != draft_id {
                return None;
            }
            let mut next = entry.clone();
            next.provisional = None;
            Some(next)
        })
    }

    /// The shared scan behind the settle / unmark passes:
    /// every branch head of every index plus every saved
    /// assembly, applying `f` to each entry; a branch whose
    /// entries change gets one new commit, assemblies are
    /// rewritten in place.
    fn rewrite_provisional_entries(
        &self,
        author: &str,
        message: &str,
        f: impl Fn(&IndexEntry) -> Option<IndexEntry>,
    ) -> SResult<()> {
        let indexes = self.list_indexes(None)?;
        for index in &indexes {
            for branch in self.list_branches(&index.id)? {
                let Some(head_id) = self.branch_head(&index.id, &branch)? else {
                    continue;
                };
                let head = self.get_commit(&head_id)?;
                let mut entries = head.entries.clone();
                let mut hits: Vec<(usize, IndexEntry)> = Vec::new();
                for (pos, entry) in entries.iter().enumerate() {
                    if let Some(new_entry) = f(entry) {
                        hits.push((pos, new_entry));
                    }
                }
                if !hits.is_empty() {
                    for (pos, new_entry) in hits {
                        entries[pos] = new_entry;
                    }
                    self.create_commit(&index.id, &branch, author, message, entries)?;
                }
            }
        }
        let asm_rows: Vec<(String, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id, entries_json FROM assemblies")
                .map_err(db_err)?;
            let mapped = stmt
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(db_err)?;
            mapped.collect::<Result<Vec<_>, _>>().map_err(db_err)?
        };
        for (asm_id, entries_json) in &asm_rows {
            let mut entries: Vec<IndexEntry> =
                serde_json::from_str(entries_json).unwrap_or_default();
            let mut hits: Vec<(usize, IndexEntry)> = Vec::new();
            for (pos, entry) in entries.iter().enumerate() {
                if let Some(new_entry) = f(entry) {
                    hits.push((pos, new_entry));
                }
            }
            if !hits.is_empty() {
                for (pos, new_entry) in hits {
                    entries[pos] = new_entry;
                }
                self.conn
                    .execute(
                        "UPDATE assemblies SET entries_json=?2 WHERE id=?1",
                        params![asm_id, serde_json::to_string(&entries).unwrap_or_default()],
                    )
                    .map_err(db_err)?;
            }
        }
        Ok(())
    }

    /// Split ONE language line out of a module into a NEW
    /// module of its own (user ruling 2026-12-03, approved
    /// 17:11) — the mirror of the dual-route merge above:
    /// where a merge dissolves a source INTO a target, the
    /// split moves a whole language line OUT into a newborn
    /// module in the same folder, and one composite undo
    /// (`undo_split_out_language_line`) merges it back.
    ///
    /// What moves is the WHOLE line under the standing
    /// effective-language caliber (`binding_lang_of`: the
    /// version row's own stamp, else its rendition's birth
    /// language, else Chinese) — every published version of
    /// the language plus its parked drafts, and the working
    /// draft too when its effective language is the leaving
    /// line (a working draft whose language stays does not
    /// move; the single working slot is per rendition row,
    /// so each row's draft is judged by its own language,
    /// exactly like every other row). Version rows are
    /// never rewritten: id, number, language stamp, pages
    /// and status all survive verbatim — only the row's
    /// home changes, and when a whole rendition leaves, not
    /// even that (the rendition itself is re-homed).
    ///
    /// References follow the versions they pin: index and
    /// assembly entries naming the source module are
    /// re-pointed at the new module exactly when the
    /// version they resolve to leaves (locked entries by
    /// their pinned version; follow-latest entries by their
    /// anchor language, the resolve path's own caliber);
    /// entries resolving to staying versions are untouched.
    /// Version-level records (use_sel, language mounts)
    /// travel with the version rows they name. Page-binding
    /// rows are never deleted: a binding whose both
    /// endpoints move is re-filed under the new module, and
    /// a binding with one endpoint staying becomes a
    /// cross-module binding in place, which the
    /// version-id-based resolution already reads. Showroom
    /// pins name version ids only, so they follow by
    /// construction; submission / export manifests are
    /// historical artifacts and are NOT rewritten.
    ///
    /// The whole split is ONE transaction: any failure
    /// rolls the order back whole. A module with fewer than
    /// two language lines refuses (there is nothing to
    /// split out of), as does a line the module does not
    /// hold.
    pub fn split_out_language_line(
        &self,
        unit_id: &str,
        lang: &str,
        new_name: &str,
    ) -> SResult<SplitOutRecord> {
        let lang = lang_code_of(lang);
        if lang.is_empty() {
            return Err("拆出语言为空，无法拆出".into());
        }
        let name = new_name.trim();
        if name.is_empty() {
            return Err("新模块名称为空，无法拆出".into());
        }
        let unit = self
            .get_unit(unit_id)
            .map_err(|_| "要拆出的模块不存在或已被删除".to_string())?;
        // The line computation reads the unit's RAW version
        // rows (snapshot caliber — trashed-overlay rows
        // included, since a trashed version of the leaving
        // language is still part of the line and must not
        // be left behind speaking it).
        let snap = self.snapshot_unit(unit_id)?;
        let mut lines: std::collections::BTreeMap<String, Vec<VersionRowSnap>> =
            std::collections::BTreeMap::new();
        for row in &snap.versions {
            let code = self.binding_lang_of(&row.id);
            lines.entry(code).or_default().push(row.clone());
        }
        if lines.len() < 2 {
            return Err("这个模块只有一种语言，无法拆出".into());
        }
        let Some(moving) = lines.get(&lang).cloned() else {
            return Err("这个模块没有该语言的版本，无法拆出".into());
        };
        let moving_ids: HashSet<String> =
            moving.iter().map(|r| r.id.clone()).collect();
        // Before images of the small records the split
        // re-points (captured by the version ids they name —
        // only rows naming a moving version can change).
        let use_sel_before = self.use_sel_rows_for_versions(&moving_ids)?;
        let mounts_before = self.lang_mount_rows_for_versions(&moving_ids)?;

        let tx = if self.conn.is_autocommit() {
            Some(self.conn.unchecked_transaction().map_err(db_err)?)
        } else {
            None
        };
        let outcome = self.split_out_language_line_inner(
            &unit,
            &snap,
            &lang,
            name,
            &moving,
            &moving_ids,
            use_sel_before,
            mounts_before,
        );
        match (outcome, tx) {
            (Ok(record), Some(tx)) => {
                tx.commit().map_err(db_err)?;
                Ok(record)
            }
            (Ok(record), None) => Ok(record),
            (Err(e), _) => Err(e),
        }
    }

    /// The split's body, run inside the caller's
    /// transaction guard (see `split_out_language_line`):
    /// every write below lands on the shared connection, so
    /// an Err anywhere leaves the caller's transaction to
    /// roll the whole order back.
    fn split_out_language_line_inner(
        &self,
        unit: &UnitRec,
        snap: &UnitSnapshot,
        lang: &str,
        name: &str,
        moving: &[VersionRowSnap],
        moving_ids: &HashSet<String>,
        use_sel_before: Vec<UseSelSnap>,
        mounts_before: Vec<LangMountSnap>,
    ) -> SResult<SplitOutRecord> {
        let unit_id = unit.id.as_str();
        // The new module's birth shape is the import / copy
        // one (`create_unit`): same folder, same group and
        // maintainer, the source's description, the leaving
        // line as its lead language.
        let new_unit = self.create_unit(
            name,
            unit.folder_id.as_deref(),
            &unit.group_id,
            &unit.maintainer,
            lang,
            &unit.description,
        )?;
        let new_id = new_unit.id.clone();

        // --- move the line, rendition by rendition ---
        let mut created_renditions: Vec<RenditionRec> = Vec::new();
        let mut rehomed_renditions: Vec<RenditionRec> = Vec::new();
        let mut mixed: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let mut rehomed: HashSet<String> = HashSet::new();
        for rend in &snap.renditions {
            let rows: Vec<&VersionRowSnap> = snap
                .versions
                .iter()
                .filter(|v| v.rendition_id == rend.id)
                .collect();
            let leaving = rows
                .iter()
                .filter(|v| moving_ids.contains(&v.id))
                .count();
            if leaving == 0 {
                continue;
            }
            if leaving == rows.len() {
                // The whole rendition leaves: re-home the
                // row itself; its versions keep even their
                // rendition_id.
                self.conn
                    .execute(
                        "UPDATE renditions SET unit_id=?2 WHERE id=?1",
                        params![rend.id, new_id],
                    )
                    .map_err(db_err)?;
                let mut after = rend.clone();
                after.unit_id = new_id.clone();
                rehomed.insert(rend.id.clone());
                rehomed_renditions.push(after);
            } else {
                // A mixed rendition: the new module gets a
                // rendition with the SAME form and birth
                // language, so every moved row's effective
                // language is preserved exactly (a moved row
                // with an empty stamp had the rendition's
                // birth language as its effective one, and
                // the twin row carries the same birth
                // language). Each (form, lang) pair is
                // requested at most once — source renditions
                // are unique per (form, lang) and the new
                // module starts empty — so every return here
                // is a birth.
                let born =
                    self.get_or_create_rendition(&new_id, &rend.form, &rend.lang)?;
                created_renditions.push(born.clone());
                mixed.insert(rend.id.clone(), born.id.clone());
                for row in rows.iter().filter(|v| moving_ids.contains(&v.id)) {
                    self.conn
                        .execute(
                            "UPDATE versions SET rendition_id=?2 WHERE id=?1",
                            params![row.id, born.id],
                        )
                        .map_err(db_err)?;
                }
            }
        }
        // The moved rows' after images, re-read so the
        // record names the stored rows exactly.
        let mut moved_versions: Vec<SplitVersionMove> = Vec::new();
        for row in moving {
            let after = self.snapshot_version_row(&row.id)?;
            moved_versions.push(SplitVersionMove {
                before: row.clone(),
                after,
            });
        }

        // --- version-level records travel with the rows ---
        for row in &use_sel_before {
            let target = if rehomed.contains(&row.rendition_id) {
                Some((new_id.clone(), row.rendition_id.clone()))
            } else {
                mixed
                    .get(&row.rendition_id)
                    .map(|r2| (new_id.clone(), r2.clone()))
            };
            if let Some((nu, nr)) = target {
                self.conn
                    .execute(
                        "UPDATE version_use_sel SET unit_id=?3, rendition_id=?4 WHERE unit_id=?1 AND rendition_id=?2",
                        params![row.unit_id, row.rendition_id, nu, nr],
                    )
                    .map_err(db_err)?;
            }
        }
        for vid in moving_ids {
            self.conn
                .execute(
                    "UPDATE version_lang_mounts SET unit_id=?2 WHERE unit_id=?1 AND version_id=?3",
                    params![unit_id, new_id, vid.as_str()],
                )
                .map_err(db_err)?;
        }
        // Bindings whose BOTH endpoints move are re-filed
        // under the new module; mixed-endpoint rows keep
        // the source's filing and become cross-module
        // bindings in place (never deleted).
        let mut bindings_moved: Vec<BindingUnitMove> = Vec::new();
        for b in &snap.bindings {
            if moving_ids.contains(&b.from_version_id)
                && moving_ids.contains(&b.to_version_id)
            {
                self.conn
                    .execute(
                        "UPDATE page_bindings SET unit_id=?2 WHERE id=?1",
                        params![b.id, new_id],
                    )
                    .map_err(db_err)?;
                bindings_moved.push(BindingUnitMove {
                    binding_id: b.id.clone(),
                    from_unit_id: unit_id.to_string(),
                    to_unit_id: new_id.clone(),
                });
            }
        }

        // --- entries follow the versions they resolve to ---
        let entries = self.split_rewrite_entry_rows(
            "index_commits",
            unit_id,
            &new_id,
            &rehomed,
            &mixed,
            moving_ids,
            lang,
        )?;
        let assemblies = self.split_rewrite_entry_rows(
            "assemblies",
            unit_id,
            &new_id,
            &rehomed,
            &mixed,
            moving_ids,
            lang,
        )?;

        let use_sel_after = self.use_sel_rows_for_versions(moving_ids)?;
        let mounts_after = self.lang_mount_rows_for_versions(moving_ids)?;
        Ok(SplitOutRecord {
            source_unit_id: unit_id.to_string(),
            lang: lang.to_string(),
            new_unit,
            moved_versions,
            created_renditions,
            rehomed_renditions,
            use_sel_before,
            use_sel_after,
            mounts_before,
            mounts_after,
            bindings_moved,
            entries,
            assemblies,
        })
    }

    /// Re-point one entries-carrying table's rows
    /// (`index_commits` / `assemblies` — both store a
    /// `Vec<IndexEntry>` as JSON) at the split-out module,
    /// returning the before / after images of every row
    /// actually rewritten. An entry moves exactly when the
    /// version it resolves to leaves:
    ///
    /// * its rendition was re-homed whole — the entry's
    ///   unit follows (the rendition id is unchanged);
    /// * its rendition was mixed and the entry is LOCKED
    ///   on a moving version, or FOLLOW-LATEST anchored on
    ///   the leaving language (the entry's own stamp, else
    ///   the rendition's birth language — the resolve
    ///   path's anchor caliber) — the entry follows BOTH
    ///   the rendition twin and the unit, so its resolution
    ///   lands on the very versions it resolved to before.
    ///
    /// Entries resolving to staying versions, and rows
    /// whose stored JSON does not parse, are left byte-for-
    /// byte untouched.
    fn split_rewrite_entry_rows(
        &self,
        table: &str,
        source_unit: &str,
        new_unit: &str,
        rehomed: &HashSet<String>,
        mixed: &std::collections::HashMap<String, String>,
        moving_ids: &HashSet<String>,
        lang: &str,
    ) -> SResult<Vec<IndexEntriesSnap>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT id, entries_json FROM {table}"))
            .map_err(db_err)?;
        let raw = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        drop(stmt);
        let mut snaps: Vec<IndexEntriesSnap> = Vec::new();
        for (row_id, before) in raw {
            let Ok(mut entries) =
                serde_json::from_str::<Vec<IndexEntry>>(&before)
            else {
                continue;
            };
            let mut changed = false;
            for e in entries.iter_mut() {
                if e.unit_id.0 != source_unit {
                    continue;
                }
                if rehomed.contains(e.rendition_id.0.as_str()) {
                    e.unit_id = crate::model::Id(new_unit.to_string());
                    changed = true;
                } else if let Some(twin) = mixed.get(e.rendition_id.0.as_str()) {
                    let follows = match &e.policy {
                        crate::model::EntryPolicy::Locked { version_id } => {
                            moving_ids.contains(&version_id.0)
                        }
                        crate::model::EntryPolicy::FollowLatest => {
                            let mut anchor = lang_code_of(&e.lang);
                            if anchor.is_empty() {
                                anchor = self
                                    .get_rendition(&e.rendition_id.0)
                                    .map(|r| lang_code_of(&r.lang))
                                    .unwrap_or_default();
                                if anchor.is_empty() {
                                    anchor = "zh".to_string();
                                }
                            }
                            anchor == lang
                        }
                    };
                    if follows {
                        e.rendition_id = crate::model::Id(twin.clone());
                        e.unit_id = crate::model::Id(new_unit.to_string());
                        changed = true;
                    }
                }
            }
            if changed {
                let after = serde_json::to_string(&entries).unwrap_or_default();
                self.conn
                    .execute(
                        &format!("UPDATE {table} SET entries_json=?2 WHERE id=?1"),
                        params![row_id, after],
                    )
                    .map_err(db_err)?;
                snaps.push(IndexEntriesSnap {
                    commit_id: row_id,
                    before,
                    after,
                });
            }
        }
        Ok(snaps)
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
        // The unit's versions die in this cascade; any of
        // them sitting in the trash as a version row of its
        // own dies here too. Left behind, such a row points
        // at a version that no longer exists, and its own
        // purge could only refuse ("版本不存在") and roll
        // back — the row stayed in the bin forever
        // (trash-delete diagnosis 2026-12-03). Every caller
        // of this cascade destroys the unit outright
        // (purge, permanent delete, merge dissolve and its
        // undo/redo), so no caller wants the overlay rows
        // kept. Runs first, while the versions still exist
        // for the subquery.
        conn.execute(
            "DELETE FROM trash_items WHERE kind = 'version' AND object_id IN (SELECT v.id FROM versions v JOIN renditions r ON v.rendition_id = r.id WHERE r.unit_id = ?1)",
            params![unit_id],
        )
        .map_err(db_err)?;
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
                // The delete itself: an orphan row — one
                // whose version is already gone because its
                // unit was purged or dissolved while this
                // row sat in the bin (bins written before
                // delete_unit_rows learned to clear such
                // rows still carry them) — deletes 0 rows,
                // and that is the state a purge wants
                // anyway. Refusing here ("版本不存在")
                // rolled the whole transaction back and
                // stranded the row in the bin forever
                // (trash-delete diagnosis 2026-12-03);
                // instead the cascade above has run its
                // no-op course and the row itself drops
                // below with the others.
                tx.execute("DELETE FROM versions WHERE id=?1", params![oid])
                    .map_err(db_err)?;
            }
            other => return Err(format!("unknown trash kind: {other}")),
        }
        tx.execute("DELETE FROM trash_items WHERE id=?1", params![rec.id])
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        if rec.kind == "version" {
            // Provisional unmark (user ruling 2026-12-03):
            // the purged row is gone for good — if it was a
            // draft entries were waiting for, their marks
            // come off (a draft merely sitting in the trash
            // kept them: it still existed, and a restore
            // resumes the wait). Best-effort: the purge has
            // landed.
            let _ = self.unmark_provisional_on_draft_gone(oid, "系统");
        }
        Ok(rec)
    }
}
