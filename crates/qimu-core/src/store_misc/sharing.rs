//! Shares, coded/link shares, the personal library and the
//! item access checks (share / scope / guest reachability).

use crate::auth::{new_id, new_share_code, now_ms};
use crate::store::*;
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

impl Store {
    pub fn create_share(
        &self,
        item_kind: &str,
        item_id: &str,
        title: &str,
        from_user: &str,
        target_kind: &str,
        target_id: &str,
        note: &str,
    ) -> SResult<String> {
        Ok(self
            .create_share_coded(
                item_kind,
                item_id,
                title,
                from_user,
                target_kind,
                target_id,
                note,
                0,
            )?
            .0)
    }

    /// Create a share carrying its org share code and expiry
    /// (share-code ruling 2026-11-30). Every server share gets
    /// a code: 8 characters from the unambiguous alphabet in
    /// `auth`, unique among live (unexpired) shares —
    /// generation retries on collision, and a code freed by
    /// expiry may be handed out again. `expires_ms` of 0
    /// means the share never expires. Returns (id, code).
    pub fn create_share_coded(
        &self,
        item_kind: &str,
        item_id: &str,
        title: &str,
        from_user: &str,
        target_kind: &str,
        target_id: &str,
        note: &str,
        expires_ms: i64,
    ) -> SResult<(String, String)> {
        let now = now_ms();
        let mut code = String::new();
        for _ in 0..32 {
            let candidate = new_share_code();
            let clash: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM shares WHERE code=?1 AND (expires_ms=0 OR expires_ms>?2)",
                    params![candidate, now],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if clash == 0 {
                code = candidate;
                break;
            }
        }
        if code.is_empty() {
            return Err("分享码生成失败，请重试".into());
        }
        let id = new_id("shr2");
        self.conn
            .execute(
                "INSERT INTO shares(id, item_kind, item_id, title, from_user, target_kind, target_id, note, created_ms, code, expires_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![id, item_kind, item_id, title, from_user, target_kind, target_id, note, now, code, expires_ms],
            )
            .map_err(db_err)?;
        Ok((id, code))
    }

    /// Record that `user_id` resolved this share by its code.
    /// A claim makes the share reach the claimer exactly as
    /// if it had been targeted at them — the code is the
    /// credential (share-code ruling 2026-11-30). A claim
    /// never extends the share's life: past expiry the share
    /// is closed to recipients and claimers alike.
    pub fn claim_share(&self, share_id: &str, user_id: &str) -> SResult<()> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO share_claims(share_id, user_id, claimed_ms) VALUES(?1,?2,?3)",
                params![share_id, user_id, now_ms()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// The recipient deletes their share record (user
    /// ruling 2026-12-15): the dismissal is per-user —
    /// a dept/group share keeps reaching everyone else —
    /// and it stops updates for this user: the inbox
    /// drops the record and `share_reaches_user` no
    /// longer grants through it, claim included. Already
    /// saved/cached copies are untouched. Returns false
    /// when no such share exists.
    pub fn dismiss_share(&self, share_id: &str, user_id: &str) -> SResult<bool> {
        let exists: bool = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM shares WHERE id=?1",
                params![share_id],
                |r| r.get::<_, i64>(0),
            )
            .map_err(db_err)?
            > 0;
        if !exists {
            return Ok(false);
        }
        self.conn
            .execute(
                "INSERT OR IGNORE INTO share_dismissals(share_id, user_id, dismissed_ms) VALUES(?1,?2,?3)",
                params![share_id, user_id, now_ms()],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM share_claims WHERE share_id=?1 AND user_id=?2",
                params![share_id, user_id],
            )
            .map_err(db_err)?;
        Ok(true)
    }

    /// Share ids this user dismissed (deleted their
    /// record of): the inbox and access scans skip them.
    pub fn dismissed_share_ids(
        &self,
        user_id: &str,
    ) -> SResult<std::collections::HashSet<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT share_id FROM share_dismissals WHERE user_id=?1")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![user_id], |r| r.get::<_, String>(0))
            .map_err(db_err)?;
        let mut out = std::collections::HashSet::new();
        for row in rows {
            out.insert(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Withdraw a share (user ruling 2026-12-15, share
    /// model — separate from organization publication):
    /// deleting a share one issued oneself withdraws it —
    /// recipients who never cached/saved it can no longer
    /// receive it, already-cached copies stand untouched,
    /// and updates stop (the row, its claims and its
    /// dismissals go, so inbox / resolve / access grant
    /// all close at once). The group owner, a super
    /// admin, or the corresponding-level dept_admin may
    /// likewise withdraw a share issued into the group. A recipient's own delete is the
    /// per-user dismissal above, never this. Returns
    /// None when no such share exists, Some(false) when
    /// the actor holds no withdraw right.
    pub fn withdraw_share(
        &self,
        share_id: &str,
        actor: &UserRec,
    ) -> SResult<Option<bool>> {
        let row: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT from_user, target_kind, target_id FROM shares WHERE id=?1",
                params![share_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_err)?;
        let Some((from_user, target_kind, target_id)) = row else {
            return Ok(None);
        };
        let mut allowed = from_user == actor.id || actor.role == "super";
        if !allowed && target_kind == "group" {
            if let Some((_, owner)) = self.custom_group(&target_id)? {
                allowed = owner == actor.id;
            }
            // A group share's management sits with the
            // corresponding-level-or-above admin (share
            // architecture, 2026-12-15): a dept_admin
            // over the sender's department subtree may
            // withdraw it, as for a publication.
            if !allowed && actor.role == "dept_admin" {
                let mine = self.user_dept_ids(&actor.id)?;
                let theirs = self.user_dept_ids(&from_user)?;
                for r in &mine {
                    for s in &theirs {
                        if self.dept_within(s, r)? {
                            allowed = true;
                        }
                    }
                }
            }
        }
        if !allowed {
            return Ok(Some(false));
        }
        self.conn
            .execute("DELETE FROM shares WHERE id=?1", params![share_id])
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM share_claims WHERE share_id=?1",
                params![share_id],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM share_dismissals WHERE share_id=?1",
                params![share_id],
            )
            .map_err(db_err)?;
        Ok(Some(true))
    }

    /// Withdraw every share the actor issued of one item
    /// (the sender's seat on their own card): same
    /// landing as `withdraw_share`, counted. Only the
    /// sender's own shares go — a group owner's withdraw
    /// of someone else's group share is per-record.
    pub fn withdraw_my_shares_of(
        &self,
        item_kind: &str,
        item_id: &str,
        actor: &UserRec,
    ) -> SResult<usize> {
        let ids: Vec<String> = self
            .list_shares()?
            .into_iter()
            .filter(|s| {
                s["item_kind"] == item_kind
                    && s["item_id"] == item_id
                    && s["from_user"] == actor.id.as_str()
            })
            .filter_map(|s| s["id"].as_str().map(str::to_string))
            .collect();
        let mut n = 0;
        for id in &ids {
            if self.withdraw_share(id, actor)? == Some(true) {
                n += 1;
            }
        }
        Ok(n)
    }

    pub fn share_claimed_by(&self, share_id: &str, user_id: &str) -> SResult<bool> {
        let n: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM share_claims WHERE share_id=?1 AND user_id=?2",
                params![share_id, user_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(n > 0)
    }

    /// Create a true-link share row (true-link ruling
    /// 2026-11-30, DESIGN §2/§3): the package bytes already
    /// sit in the content-addressed file store under
    /// `file_hash`; this row is the token's metadata. Only
    /// the token's SHA-256 is stored (`token_hash`) — the
    /// token itself never touches the database.
    #[allow(clippy::too_many_arguments)]
    pub fn create_link_share(
        &self,
        token_hash: &str,
        title: &str,
        kind: &str,
        note: &str,
        from_user: &str,
        file_hash: &str,
        file_name: &str,
        size: i64,
        expires_ms: i64,
    ) -> SResult<()> {
        self.conn
            .execute(
                "INSERT INTO link_shares(token_hash, title, kind, note, from_user, file_hash, file_name, size, created_ms, expires_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![token_hash, title, kind, note, from_user, file_hash, file_name, size, now_ms(), expires_ms],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// One true-link share by token hash, metadata only —
    /// the resolve face. `from_name` is resolved the way
    /// list_shares resolves it.
    pub fn get_link_share(&self, token_hash: &str) -> SResult<Option<serde_json::Value>> {
        let row = self
            .conn
            .query_row(
                "SELECT title, kind, note, from_user, file_hash, file_name, size, created_ms, expires_ms FROM link_shares WHERE token_hash=?1",
                params![token_hash],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, i64>(8)?,
                    ))
                },
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })
            .map_err(db_err)?;
        let Some((
            title,
            kind,
            note,
            from_user,
            file_hash,
            file_name,
            size,
            created_ms,
            expires_ms,
        )) = row
        else {
            return Ok(None);
        };
        let from_name = self
            .list_users()?
            .iter()
            .find(|u| u.id == from_user)
            .map(|u| u.display_name.clone())
            .unwrap_or(from_user.clone());
        Ok(Some(serde_json::json!({
            "title": title,
            "kind": kind,
            "note": note,
            "from_user": from_user,
            "from_name": from_name,
            "file_hash": file_hash,
            "file_name": file_name,
            "size": size,
            "created_ms": created_ms,
            "expires_ms": expires_ms,
        })))
    }

    /// Delete a true-link share row (expiry sweep). The
    /// package file stays in the content-addressed store:
    /// it is shared by hash and its reclamation is the
    /// file store's own concern (DESIGN §3).
    pub fn delete_link_share(&self, token_hash: &str) -> SResult<()> {
        self.conn
            .execute(
                "DELETE FROM link_shares WHERE token_hash=?1",
                params![token_hash],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Delete every expired true-link share row; returns
    /// how many were swept. Called on link creation so the
    /// table self-cleans without a background job.
    pub fn sweep_expired_link_shares(&self) -> SResult<usize> {
        let n = self
            .conn
            .execute(
                "DELETE FROM link_shares WHERE expires_ms>0 AND expires_ms<=?1",
                params![now_ms()],
            )
            .map_err(db_err)?;
        Ok(n)
    }

    pub fn list_shares(&self) -> SResult<Vec<serde_json::Value>> {
        let users = self.list_users()?;
        let name_of = |uid: &str| {
            users
                .iter()
                .find(|u| u.id == uid)
                .map(|u| u.display_name.clone())
                .unwrap_or_else(|| uid.to_string())
        };
        let mut stmt = self
            .conn
            .prepare("SELECT id, item_kind, item_id, title, from_user, target_kind, target_id, note, created_ms, code, expires_ms FROM shares ORDER BY created_ms DESC")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "item_kind": r.get::<_, String>(1)?,
                    "item_id": r.get::<_, String>(2)?,
                    "title": r.get::<_, String>(3)?,
                    "from_user": r.get::<_, String>(4)?,
                    "from_name": name_of(&r.get::<_, String>(4)?),
                    "target_kind": r.get::<_, String>(5)?,
                    "target_id": r.get::<_, String>(6)?,
                    "note": r.get::<_, String>(7)?,
                    "created_ms": r.get::<_, i64>(8)?,
                    "code": r.get::<_, String>(9)?,
                    "expires_ms": r.get::<_, i64>(10)?,
                }))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn get_showroom(&self, id: &str) -> SResult<Option<ShowroomRec>> {
        Ok(self.list_showroom(None)?.into_iter().find(|r| r.id == id))
    }

    pub fn add_library_entry(
        &self,
        user_id: &str,
        item_kind: &str,
        item_id: &str,
        title: &str,
        folder: &str,
    ) -> SResult<String> {
        if let Some(existing) = self
            .list_library(user_id)?
            .iter()
            .find(|e| e["item_id"] == item_id && e["item_kind"] == item_kind)
        {
            return Ok(existing["id"].as_str().unwrap_or_default().to_string());
        }
        let id = new_id("lib");
        self.conn
            .execute(
                "INSERT INTO library_entries(id, user_id, item_kind, item_id, title, folder, added_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![id, user_id, item_kind, item_id, title, folder, now_ms()],
            )
            .map_err(db_err)?;
        Ok(id)
    }

    pub fn list_library(&self, user_id: &str) -> SResult<Vec<serde_json::Value>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, item_kind, item_id, title, folder, added_ms FROM library_entries WHERE user_id=?1 ORDER BY added_ms DESC")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![user_id], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "item_kind": r.get::<_, String>(1)?,
                    "item_id": r.get::<_, String>(2)?,
                    "title": r.get::<_, String>(3)?,
                    "folder": r.get::<_, String>(4)?,
                    "added_ms": r.get::<_, i64>(5)?,
                }))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn remove_library_entry(&self, id: &str, user_id: &str) -> SResult<()> {
        self.conn
            .execute(
                "DELETE FROM library_entries WHERE id=?1 AND user_id=?2",
                params![id, user_id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Can this user access a showroom item at item level: it is live and
    /// (its source group is visible, or it was shared to them / their
    /// department / one of their custom groups), or they submitted it and
    /// still have source access. A library reference never grants access.
    pub fn showroom_item_access(&self, user: &UserRec, item: &ShowroomRec) -> SResult<bool> {
        if user.role == "super" {
            return Ok(true);
        }
        // Canonical anchor (line SR1-a): the canonical
        // index's group is the item's source for visibility.
        // (The legacy source-index leg retired with the old
        // index model in retire batch 5.)
        let source_visible = match &item.canon_index_id {
            Some(id) => match self.get_module_index(id) {
                Ok(Some(index)) => self.can_see_group(user, &index.group_id)?,
                _ => false,
            },
            None => false,
        };
        if item.submitted_by == user.id {
            return Ok(item.canon_index_id.is_none() || source_visible);
        }
        if item.state != "live" {
            return Ok(false);
        }
        if source_visible {
            return Ok(true);
        }
        if self.scope_reaches_user(user, &item.scope, &item.submitted_by)? {
            return Ok(true);
        }
        self.share_reaches_user(user, "showroom", &item.id)
    }

    /// Does a publication scope (§7.8) reach this user?
    ///
    /// Department tiers anchor on the **submitter's** department — the
    /// same anchoring the index scope uses — so a submission from a
    /// leaf department never accidentally covers the company. A
    /// submitter with no department has no range to scope to; the
    /// submission is rejected at submit time rather than silently
    /// publishing to nobody.
    ///
    /// `private` never grants anything here: it means the pre-scope
    /// behavior, where the source group and explicit shares decide.
    pub fn scope_reaches_user(
        &self,
        user: &UserRec,
        scope: &str,
        owner_id: &str,
    ) -> SResult<bool> {
        if scope == SCOPE_ORG_PUBLIC {
            return Ok(true);
        }
        if scope == "private" {
            return Ok(false);
        }
        if let Some(gid) = scope.strip_prefix(SCOPE_GROUP_PREFIX) {
            return Ok(self
                .list_custom_groups_for(&user.id)?
                .iter()
                .any(|g| g["id"].as_str() == Some(gid)));
        }
        let owner_depts = self.user_dept_ids(owner_id)?;
        let my_depts = self.user_dept_ids(&user.id)?;
        if owner_depts.is_empty() || my_depts.is_empty() {
            return Ok(false);
        }
        for anchor in &owner_depts {
            match scope {
                "dept" => {
                    if my_depts.iter().any(|d| d == anchor) {
                        return Ok(true);
                    }
                }
                "dept_sub" => {
                    for d in &my_depts {
                        if self.dept_within(d, anchor)? {
                            return Ok(true);
                        }
                    }
                }
                "parent_org" => {
                    if let Some(parent) = self.dept_parent_of(anchor)? {
                        for d in &my_depts {
                            if self.dept_within(d, &parent)? {
                                return Ok(true);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(false)
    }

    /// The direct parent of a department row (None at the root). The
    /// `parent_org` tier means "one step up the submitter's chain,
    /// including that node's own subtree", so this is the only
    /// lookup that tier needs.
    pub fn dept_parent_of(&self, dept_id: &str) -> SResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT parent_id FROM departments WHERE id=?1",
                params![dept_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(db_err)
            .map(Option::flatten)
    }

    /// Does a live share of (item_kind, item_id) reach this
    /// user — targeted at them directly, at a department they
    /// belong to (sub-departments included), or at a custom
    /// group they are a member of? This is the share-as-grant
    /// scan the showroom access funnel has always run; the
    /// unit / index funnels run it under their own kinds
    /// (share extension, user ruling 2026-11-30). Only share
    /// records are scanned — a library reference never grants
    /// access.
    pub fn share_reaches_user(
        &self,
        user: &UserRec,
        item_kind: &str,
        item_id: &str,
    ) -> SResult<bool> {
        let my_depts = self.user_dept_ids(&user.id)?;
        let my_groups: Vec<String> = self
            .list_custom_groups_for(&user.id)?
            .iter()
            .filter_map(|g| g["id"].as_str().map(|s| s.to_string()))
            .collect();
        let claimed: HashSet<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT share_id FROM share_claims WHERE user_id=?1")
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![user.id], |r| r.get::<_, String>(0))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows.into_iter().collect()
        };
        // A dismissed share record grants nothing and
        // delivers no updates (user ruling 2026-12-15).
        let dismissed = self.dismissed_share_ids(&user.id)?;
        for s in self.list_shares()? {
            if s["item_kind"] != item_kind || s["item_id"] != item_id {
                continue;
            }
            if dismissed.contains(s["id"].as_str().unwrap_or("")) {
                continue;
            }
            // An expired share is closed (share-code ruling
            // 2026-11-30): it grants access to no one, not
            // even to users who claimed it while it lived.
            if share_expired(&s) {
                continue;
            }
            if claimed.contains(s["id"].as_str().unwrap_or("")) {
                return Ok(true);
            }
            match s["target_kind"].as_str() {
                Some("user") if s["target_id"] == user.id => return Ok(true),
                Some("group")
                    if my_groups
                        .iter()
                        .any(|g| Some(g.as_str()) == s["target_id"].as_str()) =>
                {
                    return Ok(true)
                }
                Some("dept") => {
                    if let Some(t) = s["target_id"].as_str() {
                        for d in &my_depts {
                            if self.dept_within(d, t)? {
                                return Ok(true);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(false)
    }

    /// A canonical module index is reachable when its group
    /// is visible to the user, or when a live share of the
    /// index itself reaches them — the share is the access
    /// grant (line SR3-d; the legacy unit/index funnels
    /// retired in batch 5). This is the access funnel of the
    /// share value domain's `module_index` kind (creation,
    /// revalidation, export).
    pub fn module_index_access(
        &self,
        user: &UserRec,
        index: &crate::module_model::ModuleIndex,
    ) -> SResult<bool> {
        Ok(self.can_see_group(user, &index.group_id)?
            || self.share_reaches_user(user, "module_index", &index.id)?)
    }

    /// The canonical versions one canon-anchored showroom item
    /// presents, entry by entry through the standing
    /// presentation read (`read_showroom_canon_entries`: pin
    /// board first, anchored commit as fallback — the same
    /// chain the published face serves), each with the
    /// presented language and exactly that language group's
    /// page entity ids. Only active formal versions present:
    /// a resolution landing on a draft or a trashed version
    /// contributes nothing (the guest funnel's standing rule,
    /// carried to the canonical arm). A legacy-anchored item,
    /// or an anchor that no longer resolves, presents nothing
    /// here — fail-closed, never a partial widening. This is
    /// the one canonical source-fact read both the derived
    /// visibility funnel and the guest funnel consume, so the
    /// two can never disagree about what a published canonical
    /// presentation shows.
    pub(crate) fn canon_presented_versions(
        &self,
        item: &ShowroomRec,
    ) -> Vec<(crate::module_model::ModuleVersion, String, Vec<String>)> {
        let Some(canon_index_id) = &item.canon_index_id else {
            return Vec::new();
        };
        let Ok(entries) = self.read_showroom_canon_entries(
            canon_index_id,
            item.canon_commit_id.as_deref(),
            None,
        ) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries {
            let Ok(Some(version)) = self.get_module_version(&entry.version_id) else {
                continue;
            };
            if version.kind != crate::module_model::VersionKind::Formal
                || version.trashed_ms.is_some()
            {
                continue;
            }
            let pages = self
                .list_module_pages(&version.id, &entry.language)
                .map(|ps| ps.into_iter().map(|pg| pg.id).collect())
                .unwrap_or_default();
            out.push((version, entry.language, pages));
        }
        out
    }

    /// Guest (anonymous) visibility of a showroom item (org-model
    /// G2/G3): live, and carrying the org_public scope. That is the
    /// whole of the anonymous visible set this phase (DESIGN §2.3).
    pub fn guest_item_visible(&self, item: &ShowroomRec) -> bool {
        item.state == "live" && scope_allows_guest(&item.scope)
    }

    /// Whether a canonical module version is among the versions
    /// some live org_public canon-anchored showroom item
    /// presents (the guest funnel's canonical arm; the legacy
    /// arm retired with the old version routes, retire batch
    /// 4): a guest reaches a canonical version only through a
    /// published presentation's source chain, never by bare
    /// version id, and only the exact formal version the
    /// presentation resolves to.
    pub fn guest_canon_published_version(&self, version_id: &str) -> SResult<bool> {
        for item in self.list_showroom(Some("live"))? {
            if !scope_allows_guest(&item.scope) {
                continue;
            }
            if self
                .canon_presented_versions(&item)
                .iter()
                .any(|(v, _, _)| v.id == version_id)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Page-level guest reach on the canonical arm: the page
    /// entity must sit in the presented language group of a
    /// version a live org_public canon-anchored item presents.
    /// A sibling page of the same version in another language
    /// group, or in no presented group, stays unreachable —
    /// the presentation shows exactly these pages and the
    /// guest funnel grants exactly what it shows.
    pub fn guest_canon_published_page(&self, page_id: &str) -> SResult<bool> {
        for item in self.list_showroom(Some("live"))? {
            if !scope_allows_guest(&item.scope) {
                continue;
            }
            if self
                .canon_presented_versions(&item)
                .iter()
                .any(|(_, _, pages)| pages.iter().any(|p| p == page_id))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
