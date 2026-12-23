//! Organisation-side storage, split out of `store.rs` along its
//! section banners (structure audit 2026-12-01): users and
//! authentication, departments, folders and groups. Every item
//! is an `impl Store` block; the move is byte-equivalent and no
//! call site changes.

use crate::auth::{hash_password, new_id, new_token, now_ms, verify_password};
use crate::store::*;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::HashSet;

// ---------- roles: the single determination point ----------

/// The three organisation roles of the relay model (PLAN §2),
/// read under the identity model (user ruling 2026-12-20):
/// `Super` and `DeptAdmin` are the administrator identity
/// standing at a level (the whole organisation, or the
/// assigned departments) and managing that level and below;
/// `Member` holds no administrator identity at all — only
/// the local identity every account always has.
/// Storage stays the TEXT column it has always been; every
/// privilege question in core and the server goes through this
/// enum instead of comparing role strings at the call site, so
/// a new check lands here once and every later line (review
/// chain, visibility derivation) reuses it. Parsing is
/// fail-closed: an unknown string reads as `Member`, never as
/// a privileged role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrgRole {
    Super,
    DeptAdmin,
    Member,
}

impl OrgRole {
    pub fn parse(role: &str) -> OrgRole {
        match role {
            "super" => OrgRole::Super,
            "dept_admin" => OrgRole::DeptAdmin,
            _ => OrgRole::Member,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            OrgRole::Super => "super",
            OrgRole::DeptAdmin => "dept_admin",
            OrgRole::Member => "member",
        }
    }

    /// The full-organisation administrator (the console role).
    pub fn is_super(&self) -> bool {
        matches!(self, OrgRole::Super)
    }

    /// May hold a department-scoped management surface at all
    /// (a super sees the whole tree, a dept_admin their subtree,
    /// a member none of it).
    pub fn can_manage_org(&self) -> bool {
        !matches!(self, OrgRole::Member)
    }

    /// May this role mint an account of `target` role at all?
    /// Department scope is a separate question — see
    /// `Store::actor_can_add_member`.
    pub fn can_mint(&self, target: OrgRole) -> bool {
        match self {
            OrgRole::Super => true,
            OrgRole::DeptAdmin => matches!(target, OrgRole::Member),
            OrgRole::Member => false,
        }
    }
}

/// One organisation-management audit row (relay model PLAN §5):
/// who acted, what they did, on whom/what, when.
#[derive(Debug, Clone, Serialize)]
pub struct OrgAuditRec {
    pub id: String,
    pub actor_id: String,
    pub actor_name: String,
    pub action: String,
    pub target_id: String,
    pub detail: String,
    pub created_ms: i64,
}

impl Store {
    // ---------- users / auth ----------

    pub fn user_count(&self) -> SResult<i64> {
        self.conn
            .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
            .map_err(db_err)
    }

    pub fn create_user(
        &self,
        username: &str,
        display_name: &str,
        password: &str,
        dept_id: Option<&str>,
        role: &str,
    ) -> SResult<UserRec> {
        // Role is an enum, never free text (audit H1): an unknown
        // role string must not land in the table, where the
        // negative `role == "member"` checks elsewhere would
        // silently treat it as an administrator. The caller's own
        // ceiling (who may mint which role) is enforced by the
        // server handler; this is the last-line invariant.
        if !matches!(role, "super" | "dept_admin" | "member") {
            return Err(format!("未知角色：{role}"));
        }
        // Minimal password policy (audit M7): no empty or short
        // passwords on any creation path.
        if password.chars().count() < 8 {
            return Err("口令至少需要 8 位".into());
        }
        // The department anchor must be a real department
        // (identity model, user ruling 2026-12-20): a
        // dept_admin's whole management scope derives from
        // this anchor, so a dangling dept id must never land
        // — it would mint an administrator of a level that
        // does not exist (and, through user_depts, a scope
        // no tree check can see). Same existence rule
        // update_user_org already enforces.
        if let Some(d) = dept_id {
            if !self.list_departments()?.iter().any(|x| x.id == d) {
                return Err("目标部门不存在".into());
            }
        }
        let id = new_id("usr");
        let hash = hash_password(password)?;
        self.conn
            .execute(
                "INSERT INTO users(id, username, display_name, password_hash, dept_id, role) VALUES(?1,?2,?3,?4,?5,?6)",
                params![id, username, display_name, hash, dept_id, role],
            )
            .map_err(db_err)?;
        if let Some(d) = dept_id {
            self.conn
                .execute(
                    "INSERT OR IGNORE INTO user_depts(user_id, dept_id) VALUES(?1,?2)",
                    params![id, d],
                )
                .map_err(db_err)?;
        }
        self.user_by_id(&id)
    }

    fn row_to_user(r: &rusqlite::Row) -> rusqlite::Result<UserRec> {
        Ok(UserRec {
            id: r.get(0)?,
            username: r.get(1)?,
            display_name: r.get(2)?,
            dept_id: r.get(3)?,
            role: r.get(4)?,
            disabled: r.get::<_, i64>(5)? != 0,
            must_change_password: r.get::<_, i64>(6)? != 0,
        })
    }

    pub fn user_by_id(&self, id: &str) -> SResult<UserRec> {
        self.conn
            .query_row(
                "SELECT id, username, display_name, dept_id, role, disabled, must_change_password FROM users WHERE id=?1",
                params![id],
                Self::row_to_user,
            )
            .map_err(db_err)
    }

    pub fn user_by_username(&self, username: &str) -> SResult<UserRec> {
        self.conn
            .query_row(
                "SELECT id, username, display_name, dept_id, role, disabled, must_change_password FROM users WHERE username=?1",
                params![username],
                Self::row_to_user,
            )
            .map_err(db_err)
    }

    pub fn list_users(&self) -> SResult<Vec<UserRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, username, display_name, dept_id, role, disabled, must_change_password FROM users ORDER BY username")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], Self::row_to_user)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn login(&self, username: &str, password: &str) -> SResult<(String, UserRec)> {
        self.login_with_ip(username, password, None)
    }

    pub fn login_with_ip(
        &self,
        username: &str,
        password: &str,
        client_ip: Option<&str>,
    ) -> SResult<(String, UserRec)> {
        self.login_carry(username, password, client_ip, None)
    }

    /// Named login carrying the client's install fields
    /// (contract §4.2, carry point 1): on success the session
    /// row remembers the install id and the install ledger is
    /// noted in passing. Statistics ride the login; a ledger
    /// failure is swallowed here so it can never fail the login
    /// itself (contract ★).
    pub fn login_with_ip_carry(
        &self,
        username: &str,
        password: &str,
        client_ip: Option<&str>,
        carry: Option<InstallCarry>,
    ) -> SResult<(String, UserRec)> {
        self.login_carry(username, password, client_ip, carry)
    }

    fn login_carry(
        &self,
        username: &str,
        password: &str,
        client_ip: Option<&str>,
        carry: Option<InstallCarry>,
    ) -> SResult<(String, UserRec)> {
        let found = self
            .conn
            .query_row(
                "SELECT id, username, display_name, dept_id, role, disabled, must_change_password, password_hash FROM users WHERE username=?1",
                params![username],
                |r| {
                    Ok((
                        UserRec {
                            id: r.get(0)?,
                            username: r.get(1)?,
                            display_name: r.get(2)?,
                            dept_id: r.get(3)?,
                            role: r.get(4)?,
                            disabled: r.get::<_, i64>(5)? != 0,
                            must_change_password: r.get::<_, i64>(6)? != 0,
                        },
                        r.get::<_, String>(7)?,
                    ))
                },
            )
            .optional()
            .map_err(db_err)?;
        let (user, hash) = match found {
            Some(pair) => pair,
            None => {
                // Timing equalization (audit M7): an unknown
                // username runs the same Argon2 verification
                // against a dummy hash, so it costs what a wrong
                // password costs and cannot be enumerated by
                // response time.
                let _ = verify_password(password, dummy_hash());
                return Err("用户名或密码不正确".into());
            }
        };
        // Verify first, report disabled second (audit M7): the
        // old order answered "account disabled" to any password,
        // an oracle for which usernames exist and are disabled.
        // Now the disabled state is revealed only to a caller who
        // proved knowledge of the password.
        if !verify_password(password, &hash) {
            return Err("用户名或密码不正确".into());
        }
        if user.disabled {
            return Err("账号已停用".into());
        }
        let token = new_token();
        let now = now_ms();
        self.conn
            .execute(
                "INSERT INTO sessions(token, user_id, created_ms, kind, client_ip, last_seen_ms, install_id, device_id) VALUES(?1,?2,?3,'user',?4,?3,?5,?6)",
                params![
                    token,
                    user.id,
                    now,
                    client_ip,
                    carry.map(|c| c.install_id),
                    carry.map(|c| c.device_id).filter(|d| !d.is_empty()),
                ],
            )
            .map_err(db_err)?;
        if let Some(c) = carry {
            if !c.install_id.is_empty() {
                let _ = self.note_client_install(
                    c.install_id,
                    client_ip,
                    c.app_version,
                    c.os,
                    Some(&user.username),
                );
            }
        }
        Ok((token, user))
    }

    /// Named sessions expire after 30 days of inactivity.
    pub fn session_by_token(&self, token: &str) -> SResult<Option<SessionRec>> {
        let row = self.conn.query_row(
            "SELECT kind, user_id, client_ip, created_ms, last_seen_ms, install_id, device_id FROM sessions WHERE token=?1",
            params![token],
            |r| {
                Ok((
                    SessionRec {
                        kind: r.get(0)?,
                        user_id: r.get(1)?,
                        client_ip: r.get(2)?,
                        created_ms: r.get(3)?,
                        last_seen_ms: r.get(4)?,
                        install_id: r.get(5)?,
                        device_id: r.get(6)?,
                    },
                    r.get::<_, Option<String>>(5)?,
                ))
            },
        );
        let (s, session_install_id) = match row {
            Ok(pair) => pair,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
            Err(e) => return Err(db_err(e)),
        };
        let now = now_ms();
        if s.user_id.is_none() || s.kind != "user" || now - s.last_seen_ms > USER_IDLE_TTL_MS {
            let _ = self
                .conn
                .execute("DELETE FROM sessions WHERE token=?1", params![token]);
            return Ok(None);
        }
        if now - s.last_seen_ms > SESSION_TOUCH_MS {
            let _ = self.conn.execute(
                "UPDATE sessions SET last_seen_ms=?2 WHERE token=?1",
                params![token, now],
            );
            // Same action chain (contract §6.3): a session this
            // installation carried in with slides its ledger row
            // too (throttled inside, best-effort).
            if let Some(install_id) = &session_install_id {
                self.slide_client_install(install_id);
            }
        }
        Ok(Some(s))
    }

    /// The seeded owner of a standalone installation: the first
    /// super-admin account (ensure_seed creates exactly one).
    pub fn seed_owner(&self) -> SResult<UserRec> {
        self.conn
            .query_row(
                "SELECT id, username, display_name, dept_id, role, disabled, must_change_password FROM users WHERE role='super' ORDER BY rowid LIMIT 1",
                [],
                Self::row_to_user,
            )
            .map_err(db_err)
    }

    /// Standalone local-server mapping (org-model standalone gap;
    /// standalone-fix §4 option 1): a tokenless loopback request is
    /// the machine's owner. The mapping runs through a formal
    /// session row — an existing unexpired owner session from this
    /// IP is reused (and slid forward by session_by_token's touch),
    /// otherwise one is minted with the normal session insert.
    /// Callers gate on standalone mode + loopback themselves; this
    /// only maintains the session.
    pub fn standalone_owner_session(&self, client_ip: Option<&str>) -> SResult<UserRec> {
        let owner = self.seed_owner()?;
        if owner.disabled {
            return Err("种子所有者账号已停用".into());
        }
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT token FROM sessions WHERE user_id=?1 AND kind='user' AND client_ip IS ?2 ORDER BY created_ms DESC LIMIT 1",
                params![owner.id, client_ip],
                |r| r.get(0),
            )
            .ok();
        if let Some(t) = existing {
            if self.session_by_token(&t)?.is_some() {
                return Ok(owner);
            }
        }
        let token = new_token();
        let now = now_ms();
        self.conn
            .execute(
                "INSERT INTO sessions(token, user_id, created_ms, kind, client_ip, last_seen_ms) VALUES(?1,?2,?3,'user',?4,?3)",
                params![token, owner.id, now, client_ip],
            )
            .map_err(db_err)?;
        Ok(owner)
    }

    pub fn logout(&self, token: &str) -> SResult<()> {
        self.conn
            .execute("DELETE FROM sessions WHERE token=?1", params![token])
            .map_err(db_err)?;
        Ok(())
    }

    /// Set or clear the first-login forced-change flag (audit
    /// H6). The server sets it on the seeded super admin when the
    /// seed password came from the built-in default.
    pub fn set_must_change_password(&self, id: &str, flag: bool) -> SResult<()> {
        self.conn
            .execute(
                "UPDATE users SET must_change_password=?2 WHERE id=?1",
                params![id, flag as i64],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Change a user's password after proving the current one
    /// (audit H6's change door). Clears the forced-change flag.
    /// Session revocation is the caller's move (the server keeps
    /// the calling session and drops the user's others).
    pub fn change_password(
        &self,
        user_id: &str,
        current: &str,
        new_password: &str,
    ) -> SResult<()> {
        let hash: String = self
            .conn
            .query_row(
                "SELECT password_hash FROM users WHERE id=?1",
                params![user_id],
                |r| r.get(0),
            )
            .map_err(|_| "用户不存在".to_string())?;
        if !verify_password(current, &hash) {
            return Err("当前口令不正确".into());
        }
        if new_password.chars().count() < 8 {
            return Err("新口令至少需要 8 位".into());
        }
        if new_password == current {
            return Err("新口令不能与当前口令相同".into());
        }
        let new_hash = hash_password(new_password)?;
        self.conn
            .execute(
                "UPDATE users SET password_hash=?2, must_change_password=0 WHERE id=?1",
                params![user_id, new_hash],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Drop every session of a user except one (used after a
    /// password change: the caller's own session survives, any
    /// session an attacker may hold does not).
    pub fn delete_other_sessions(&self, user_id: &str, keep_token: &str) -> SResult<()> {
        self.conn
            .execute(
                "DELETE FROM sessions WHERE user_id=?1 AND token<>?2",
                params![user_id, keep_token],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn set_user_disabled(&self, id: &str, disabled: bool) -> SResult<()> {
        self.conn
            .execute(
                "UPDATE users SET disabled=?2 WHERE id=?1",
                params![id, disabled as i64],
            )
            .map_err(db_err)?;
        if disabled {
            self.conn
                .execute("DELETE FROM sessions WHERE user_id=?1", params![id])
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Reassign a user's department and/or system role (super-only).
    pub fn update_user_org(
        &self,
        id: &str,
        dept_id: Option<&str>,
        role: &str,
    ) -> SResult<UserRec> {
        if !matches!(role, "super" | "dept_admin" | "member") {
            return Err(format!("未知角色：{role}"));
        }
        if let Some(d) = dept_id {
            if !self.list_departments()?.iter().any(|x| x.id == d) {
                return Err("目标部门不存在".into());
            }
        }
        let changed = self
            .conn
            .execute(
                "UPDATE users SET dept_id=?2, role=?3 WHERE id=?1",
                params![id, dept_id, role],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err("账号不存在".into());
        }
        self.conn
            .execute("DELETE FROM user_depts WHERE user_id=?1", params![id])
            .map_err(db_err)?;
        if let Some(d) = dept_id {
            self.conn
                .execute(
                    "INSERT OR IGNORE INTO user_depts(user_id, dept_id) VALUES(?1,?2)",
                    params![id, d],
                )
                .map_err(db_err)?;
        }
        self.user_by_id(id)
    }

    pub fn user_dept_ids(&self, user_id: &str) -> SResult<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT dept_id FROM user_depts WHERE user_id=?1")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![user_id], |r| r.get::<_, String>(0))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    // ---------- relay-model foundation: role scope + audit ----------
    //
    // Identity model (user ruling 2026-12-20): one account,
    // two identities. The local identity always exists and
    // owns the local library; the administrator identity
    // exists only for an administrator of some organisation
    // level, and its management scope is that level and
    // below — never a level above it, never a peer subtree
    // outside it. A super's level is the whole organisation.
    // A dept_admin's levels are the departments they are
    // assigned to; every permit below resolves through the
    // one department set `actor_dept_ids`, the same set the
    // review gate's coverage resolution reads, so no gate
    // can see a wider (or narrower) administrator than
    // another.

    /// The departments an account belongs to: the
    /// `user_depts` rows plus the primary `users.dept_id`
    /// anchor (legacy rows may carry only the anchor). For
    /// a dept_admin these are the levels their
    /// administrator identity stands at.
    pub fn actor_dept_ids(&self, actor: &UserRec) -> SResult<Vec<String>> {
        let mut ids = self.user_dept_ids(&actor.id)?;
        if let Some(d) = actor.dept_id.as_deref() {
            if !d.is_empty() && !ids.iter().any(|x| x == d) {
                ids.push(d.to_string());
            }
        }
        Ok(ids)
    }

    /// Is department `dept_id` at or below one of `actor`'s
    /// administrator levels (their own department or a
    /// descendant of it)? The single subtree question every
    /// dept_admin permit below asks.
    fn dept_at_or_below_actor(
        &self,
        actor: &UserRec,
        dept_id: &str,
    ) -> SResult<bool> {
        for own in self.actor_dept_ids(actor)? {
            if self.dept_within(dept_id, &own)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Does `actor`'s administrator identity cover user
    /// `target_id` — a super covers the whole organisation;
    /// a dept_admin covers users assigned at or below one
    /// of their levels; a member (and a guest, who never
    /// reaches a named door) covers nobody. This is the
    /// roster/contacts/grant-list scope question; the
    /// review gate keeps its own self-excluding variant
    /// (`can_review_dept_gate`).
    pub fn actor_admin_covers_user(
        &self,
        actor: &UserRec,
        target_id: &str,
    ) -> SResult<bool> {
        match OrgRole::parse(&actor.role) {
            OrgRole::Super => Ok(true),
            OrgRole::DeptAdmin => {
                self.dept_admin_covers_user(actor, target_id, false)
            }
            OrgRole::Member => Ok(false),
        }
    }

    /// May `actor` add an account of role `target_role` into
    /// department `target_dept`? This is THE member-add permit
    /// of the relay model (PLAN §2): a super anywhere; a
    /// dept_admin only members, only into their own department
    /// subtree; a member never. A missing department is a
    /// super-only landing — a dept_admin's adds always land
    /// inside their own tree (the route defaults a missing
    /// department to the dept_admin's own before asking).
    pub fn actor_can_add_member(
        &self,
        actor: &UserRec,
        target_dept: Option<&str>,
        target_role: OrgRole,
    ) -> SResult<bool> {
        let role = OrgRole::parse(&actor.role);
        if !role.can_mint(target_role) {
            return Ok(false);
        }
        match role {
            OrgRole::Super => Ok(true),
            OrgRole::DeptAdmin => match target_dept {
                Some(d) => self.dept_at_or_below_actor(actor, d),
                None => Ok(false),
            },
            OrgRole::Member => Ok(false),
        }
    }

    /// May `actor` disable or re-enable `target`'s account
    /// (audit G5, user ruling 2026-12-04 15:54)? A super
    /// anyone; a dept_admin only plain members of their own
    /// department subtree — never another dept_admin, never
    /// a super, never anyone outside the subtree or without
    /// a department; a member nobody. (The super's ban on
    /// disabling their own live account stays at the route,
    /// which owns the session identity.)
    pub fn actor_can_set_member_disabled(
        &self,
        actor: &UserRec,
        target: &UserRec,
    ) -> SResult<bool> {
        match OrgRole::parse(&actor.role) {
            OrgRole::Super => Ok(true),
            OrgRole::DeptAdmin => {
                if OrgRole::parse(&target.role) != OrgRole::Member {
                    return Ok(false);
                }
                // The target's assignment set, not only the
                // primary anchor: a member assigned into the
                // subtree through user_depts is at or below
                // the actor's level exactly as a primary-
                // anchored one is (the coverage resolution
                // reads the same set).
                for d in self.actor_dept_ids(target)? {
                    if self.dept_at_or_below_actor(actor, &d)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            OrgRole::Member => Ok(false),
        }
    }

    /// May `actor` manage (create under, rename) department
    /// `dept_id`? A super anywhere; a dept_admin only inside
    /// their own subtree; a member never.
    pub fn actor_can_manage_dept(&self, actor: &UserRec, dept_id: &str) -> SResult<bool> {
        match OrgRole::parse(&actor.role) {
            OrgRole::Super => Ok(true),
            OrgRole::DeptAdmin => self.dept_at_or_below_actor(actor, dept_id),
            OrgRole::Member => Ok(false),
        }
    }

    /// May `actor` manage folder `folder_id` on the server
    /// face (create under it, rename, note, color, move,
    /// designate its main index, delete)? A super anywhere;
    /// a dept_admin only a folder stamped with a department
    /// at or below one of their levels — the same reach as
    /// create_dept / rename_dept; a member never. An
    /// unstamped folder is organisation-level and
    /// super-only, and a missing folder reads as not
    /// permitted for a dept_admin, so the error shape leaks
    /// nothing about other departments' trees. (Audit G2
    /// closed the delete door to this scope; the identity
    /// model, user ruling 2026-12-20, makes the whole
    /// folder-maintenance surface answer to the one scope:
    /// a dept_admin who may delete their level's folder
    /// may also keep it, and may touch nothing above or
    /// beside their level.)
    pub fn actor_can_manage_folder(
        &self,
        actor: &UserRec,
        folder_id: &str,
    ) -> SResult<bool> {
        match OrgRole::parse(&actor.role) {
            OrgRole::Super => Ok(true),
            OrgRole::DeptAdmin => {
                let folder = self
                    .list_folders()?
                    .into_iter()
                    .find(|f| f.id == folder_id);
                match folder.and_then(|f| f.dept_id) {
                    Some(d) => self.dept_at_or_below_actor(actor, &d),
                    None => Ok(false),
                }
            }
            OrgRole::Member => Ok(false),
        }
    }

    /// The delete door's name for `actor_can_manage_folder`
    /// (kept for the checked delete inside core and the
    /// folder-delete scope tests).
    pub fn actor_can_delete_folder(
        &self,
        actor: &UserRec,
        folder_id: &str,
    ) -> SResult<bool> {
        self.actor_can_manage_folder(actor, folder_id)
    }

    /// Stamp a folder's department ownership (relay-model
    /// folder scoping). The server face calls this when a
    /// dept_admin creates a folder that carries no inherited
    /// department: the folder is born into the creator's
    /// department. A department id that does not exist, and
    /// a folder that does not exist, are both errors.
    pub fn set_folder_dept(
        &self,
        folder_id: &str,
        dept_id: Option<&str>,
    ) -> SResult<()> {
        if let Some(d) = dept_id {
            let exists: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM departments WHERE id=?1",
                    params![d],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if exists == 0 {
                return Err("部门不存在".into());
            }
        }
        let changed = self
            .conn
            .execute(
                "UPDATE folders SET dept_id=?2 WHERE id=?1",
                params![folder_id, dept_id],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err("文件夹不存在".into());
        }
        Ok(())
    }

    /// A folder's (scope, owner_id, origin) triple. The owner
    /// is meaningful only for products-scope folders (the
    /// product folder domain's per-user visibility, carried
    /// into the shared table by the 2026-12-05 convergence):
    /// every other scope leaves it empty. Returns None when
    /// the folder does not exist.
    pub fn folder_scope_owner(
        &self,
        folder_id: &str,
    ) -> SResult<Option<(String, String, String)>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT scope, COALESCE(owner_id,''), origin FROM folders WHERE id=?1",
            )
            .map_err(db_err)?;
        let row = stmt
            .query_row(params![folder_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .ok();
        Ok(row)
    }

    /// Stamp a products-scope folder's owner and origin (the
    /// `set_folder_dept` pattern): the server face calls this
    /// when a folder is born into the products tree through
    /// the shared folder doors, so the product faces'
    /// visibility filter (own folders + the admin catalog)
    /// keeps seeing exactly the rows it saw before the
    /// convergence.
    pub fn set_folder_owner(
        &self,
        folder_id: &str,
        owner_id: &str,
        origin: &str,
    ) -> SResult<()> {
        let changed = self
            .conn
            .execute(
                "UPDATE folders SET owner_id=?2, origin=?3 WHERE id=?1",
                params![folder_id, owner_id, origin],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err("文件夹不存在".into());
        }
        Ok(())
    }

    /// The server face's folder delete: the core layer
    /// re-checks the caller's department reach
    /// (`actor_can_delete_folder`) before deleting, so no
    /// server caller can reach the raw delete without the
    /// scope check. The local face keeps calling
    /// `delete_folder` directly — a local library has no
    /// departments and its owner is sovereign there.
    pub fn delete_folder_as(
        &self,
        actor: &UserRec,
        id: &str,
        mode: FolderDeleteMode,
    ) -> SResult<()> {
        if !self.actor_can_delete_folder(actor, id)? {
            return Err("无权删除该文件夹（超出本部门范围）".into());
        }
        self.delete_folder(id, mode, &actor.id)
    }

    /// Run one audited organisation-management mutation and
    /// its audit row in a single transaction. The closure
    /// performs the mutation and returns
    /// `(value, target_id, detail)`; this helper appends the
    /// `record_org_audit` row inside the same
    /// `BEGIN IMMEDIATE` transaction, so the change and its
    /// trail commit or roll back together. The old shape —
    /// mutate (auto-committed), then best-effort
    /// `let _ = record_org_audit(...)` — silently dropped
    /// the audit row on insert failure or a crash between
    /// the two writes, leaving e.g. a role change or a
    /// takedown standing with no record of who did it. Now
    /// an audit failure fails the whole operation: nothing
    /// happened, the caller sees the error, and the action
    /// can simply be retried. The closure must only do
    /// store writes (rollback cannot undo external side
    /// effects), and the connection must not already be in
    /// a transaction — `BEGIN IMMEDIATE` then errors rather
    /// than silently nesting (fail-closed, same shape as
    /// the review chain's decision transaction).
    pub fn audited_org_mutation<T>(
        &self,
        actor: &UserRec,
        action: &str,
        attempt: impl FnOnce() -> SResult<(T, String, String)>,
    ) -> SResult<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(db_err)?;
        let done = attempt().and_then(|(value, target_id, detail)| {
            self.record_org_audit(actor, action, &target_id, &detail)?;
            Ok(value)
        });
        match done {
            Ok(value) => match self.conn.execute_batch("COMMIT") {
                Ok(()) => Ok(value),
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

    /// Record one organisation-management action (the relay
    /// model's audit trail, PLAN §5): who acted, what they
    /// did, on whom/what, when. `detail` is a small human
    /// summary; it must never carry secrets (no passwords,
    /// no keys).
    pub fn record_org_audit(
        &self,
        actor: &UserRec,
        action: &str,
        target_id: &str,
        detail: &str,
    ) -> SResult<()> {
        self.conn
            .execute(
                "INSERT INTO org_audit(id, actor_id, actor_name, action, target_id, detail, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    new_id("aud"),
                    actor.id,
                    actor.display_name,
                    action,
                    target_id,
                    detail,
                    now_ms()
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Newest-first audit rows for the admin surface.
    pub fn list_org_audit(&self, limit: i64) -> SResult<Vec<OrgAuditRec>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, actor_id, actor_name, action, target_id, detail, created_ms FROM org_audit ORDER BY created_ms DESC, rowid DESC LIMIT ?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![limit], |r| {
                Ok(OrgAuditRec {
                    id: r.get(0)?,
                    actor_id: r.get(1)?,
                    actor_name: r.get(2)?,
                    action: r.get(3)?,
                    target_id: r.get(4)?,
                    detail: r.get(5)?,
                    created_ms: r.get(6)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    // ---------- departments / folders / groups ----------

    pub fn create_department(&self, name: &str, parent_id: Option<&str>) -> SResult<DeptRec> {
        let id = new_id("dep");
        self.conn
            .execute(
                "INSERT INTO departments(id, name, parent_id) VALUES(?1,?2,?3)",
                params![id, name, parent_id],
            )
            .map_err(db_err)?;
        Ok(DeptRec {
            id,
            name: name.into(),
            parent_id: parent_id.map(|s| s.to_string()),
        })
    }

    pub fn rename_department(&self, id: &str, name: &str) -> SResult<()> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("部门名称不能为空".into());
        }
        let changed = self
            .conn
            .execute(
                "UPDATE departments SET name=?2 WHERE id=?1",
                params![id, trimmed],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err("部门不存在".into());
        }
        Ok(())
    }

    pub fn list_departments(&self) -> SResult<Vec<DeptRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, parent_id FROM departments ORDER BY name")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(DeptRec {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    parent_id: r.get(2)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// dept id + all its ancestors (grants on an ancestor flow down to
    /// sub-departments, spec §7).
    pub fn dept_chain_up(&self, dept_id: &str) -> SResult<Vec<String>> {
        let depts = self.list_departments()?;
        let mut chain = vec![dept_id.to_string()];
        let mut visited: HashSet<String> = HashSet::from([dept_id.to_string()]);
        let mut cur = dept_id.to_string();
        loop {
            match depts
                .iter()
                .find(|d| d.id == cur)
                .and_then(|d| d.parent_id.clone())
            {
                Some(p) if visited.insert(p.clone()) => {
                    chain.push(p.clone());
                    cur = p;
                }
                _ => break,
            }
        }
        Ok(chain)
    }

    /// Create a folder. `after_id` optionally anchors the new
    /// row's position (user ruling 2026-12-02): it names the
    /// row the new folder should sit directly beneath in the
    /// tree's display order — an anchor inside the new folder's
    /// own sibling group puts the new folder right after it,
    /// and an anchor equal to `parent_id` means "first among
    /// the parent's children" (directly under the parent row).
    /// A missing anchor, or one naming neither, keeps the
    /// historical landing: the end of the sibling group.
    pub fn create_folder(
        &self,
        name: &str,
        parent_id: Option<&str>,
        scope: &str,
        after_id: Option<&str>,
    ) -> SResult<FolderRec> {
        let id = new_id("fld");
        // A child folder lives in its parent's tree: with a
        // parent, the scope is always the parent's scope, so a
        // tree can never grow a branch into another surface's
        // sidebar (sidebar isolation, user ruling 2026-11-24).
        // A root folder's scope is caller-supplied, so it is
        // validated against the five sidebar trees (audit
        // round-2 N4): free text here would mint a folder that
        // hangs on no tree at all. The same validation covers a
        // child whose parent predates scoping (empty scope) and
        // therefore falls back to the supplied value.
        let all = self.list_folders()?;
        let parent_scope = match parent_id {
            Some(pid) => all
                .iter()
                .find(|f| f.id == pid)
                .map(|f| f.scope.clone())
                .filter(|sc| !sc.is_empty()),
            None => None,
        };
        let scope = match parent_scope {
            Some(sc) => sc,
            None => validate_folder_scope(scope)?,
        };
        // Department ownership inherits the same way (relay-
        // model folder scoping): a child folder belongs to
        // its parent's department; a root folder starts
        // unstamped (organisation-level), and the server face
        // stamps a dept_admin creator's own department onto
        // unstamped creations (see the create_folder route).
        let parent_dept = match parent_id {
            Some(pid) => all
                .iter()
                .find(|f| f.id == pid)
                .and_then(|f| f.dept_id.clone()),
            None => None,
        };
        // The anchor resolves, BEFORE the insert, to the
        // sibling the new folder must sit in front of (None =
        // it is the group's last row, which the insert below
        // already achieves on its own). An anchor that names
        // no sibling and is not the parent itself leaves
        // `anchored` unset: the create degrades to the
        // historical end-of-group landing.
        let siblings: Vec<&FolderRec> = all
            .iter()
            .filter(|f| {
                f.scope == scope && f.parent_id.as_deref() == parent_id
            })
            .collect();
        let mut anchored: Option<Option<String>> = None;
        if let Some(anchor) = after_id {
            if Some(anchor) == parent_id {
                anchored = Some(siblings.first().map(|f| f.id.clone()));
            } else if let Some(pos) =
                siblings.iter().position(|f| f.id == anchor)
            {
                anchored = Some(siblings.get(pos + 1).map(|f| f.id.clone()));
            }
        }
        let sort: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(sort),0)+1 FROM folders WHERE scope=?1",
                params![scope],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT INTO folders(id, name, parent_id, sort, scope, dept_id) VALUES(?1,?2,?3,?4,?5,?6)",
                params![id, name, parent_id, sort, scope, parent_dept.as_deref()],
            )
            .map_err(db_err)?;
        // Reposition through the move machinery (same sibling
        // regroup + depth-first renumber as a drag), so the
        // anchored create shares the one ordering invariant.
        // `Some(None)` needs no move: the fresh row's sort is
        // the scope maximum, which already makes it the last
        // row of its sibling group — directly under the anchor.
        let mut sort = sort;
        if let Some(Some(before)) = &anchored {
            self.move_folder(&id, parent_id, Some(before))?;
            if let Some(me) = self
                .list_folders()?
                .into_iter()
                .find(|f| f.id == id)
            {
                sort = me.sort;
            }
        }
        Ok(FolderRec {
            id,
            name: name.into(),
            parent_id: parent_id.map(|s| s.to_string()),
            sort,
            main_index_id: None,
            scope,
            color: None,
            note: String::new(),
            origin: String::new(),
            dept_id: parent_dept,
        })
    }

    pub fn list_folders(&self) -> SResult<Vec<FolderRec>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, name, parent_id, sort, main_index_id, scope, color, note, origin, dept_id FROM folders ORDER BY sort, name",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(FolderRec {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    parent_id: r.get(2)?,
                    sort: r.get(3)?,
                    main_index_id: r.get(4)?,
                    scope: r.get(5)?,
                    color: r.get(6)?,
                    note: r.get(7)?,
                    origin: r.get(8)?,
                    dept_id: r.get(9)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Resolve a folder by NAME inside one scope's tree
    /// (relay-model filing, user ruling 2026-12-04): content
    /// entering the server carries the folder name it lived
    /// under on the submitter's side, and files under the
    /// server folder of the same name in the matching tree;
    /// no same-name folder means the content stays unfiled
    /// (「未分类」, folder NULL) for the admin to sort out.
    /// Matching is on the exact name (surrounding whitespace
    /// ignored). When several folders in the scope share the
    /// name, the pick is deterministic: a root-level folder
    /// first, then tree order (sort, then id) — the same
    /// folder every retry lands on, never a coin flip.
    pub fn folder_id_by_name(
        &self,
        scope: &str,
        name: &str,
    ) -> SResult<Option<String>> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(None);
        }
        let mut hits: Vec<FolderRec> = self
            .list_folders_in(scope)?
            .into_iter()
            .filter(|f| f.name.trim() == name)
            .collect();
        hits.sort_by(|a, b| {
            let a_root = a.parent_id.as_deref().unwrap_or("").is_empty();
            let b_root = b.parent_id.as_deref().unwrap_or("").is_empty();
            b_root
                .cmp(&a_root)
                .then(a.sort.cmp(&b.sort))
                .then(a.id.cmp(&b.id))
        });
        Ok(hits.into_iter().next().map(|f| f.id))
    }

    /// The folders of one sidebar scope, in tree order. The
    /// folder faces (the server route and the local dispatch)
    /// serve exactly this when a scope is asked for; the plain
    /// list_folders stays for id-based internal lookups (trash
    /// origins, the main-index response), where the caller's
    /// object already fixes the row.
    pub fn list_folders_in(&self, scope: &str) -> SResult<Vec<FolderRec>> {
        Ok(self
            .list_folders()?
            .into_iter()
            .filter(|f| f.scope == scope)
            .collect())
    }

    /// Pull server folders down into this library (folder sync,
    /// user ruling 2026-11-25): the user picks folders on a
    /// server and they are copied into the local library, where
    /// they stay for good — mixed into the same trees as local
    /// folders, marked origin="server".
    ///
    /// Reconciliation is by id alone (a folder's identity is its
    /// id; the name is just a detail on the id card): a row whose
    /// id already exists locally is skipped untouched, so a
    /// re-sync never duplicates a folder and never overwrites a
    /// local rename. A new row adopts the server's id verbatim —
    /// folder ids are `fld_` + 64 random bits minted by the same
    /// generator on both sides, so the id space is shared and a
    /// collision would be the same folder by construction. The
    /// server parent_id is kept verbatim too: when the parent was
    /// not picked it dangles for now and the trees surface the
    /// folder at the root; when the parent is synced later the
    /// folder re-attaches on its own. `main_index_id` is NOT
    /// copied — it designates an index on the server, which does
    /// not exist in this library. Rows with a scope outside the
    /// five sidebar trees are skipped (they would hang on no
    /// tree). Returns how many rows were inserted.
    pub fn sync_server_folders(&self, server_folders: &[FolderRec]) -> SResult<usize> {
        let existing: HashSet<String> = self
            .list_folders()?
            .into_iter()
            .map(|f| f.id)
            .collect();
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let mut inserted = 0usize;
        for f in server_folders {
            if existing.contains(&f.id) || !FOLDER_SCOPES.contains(&f.scope.as_str()) {
                continue;
            }
            tx.execute(
                "INSERT INTO folders(id, name, parent_id, sort, scope, color, note, origin) VALUES(?1,?2,?3,?4,?5,?6,?7,'server')",
                params![f.id, f.name, f.parent_id, f.sort, f.scope, f.color, f.note],
            )
            .map_err(db_err)?;
            inserted += 1;
        }
        tx.commit().map_err(db_err)?;
        Ok(inserted)
    }

    pub fn rename_folder(&self, id: &str, name: &str, lang: Option<&str>) -> SResult<()> {
        if self.object_base_name("folder", id)?.is_none() {
            return Err("文件夹不存在".into());
        }
        self.set_object_name("folder", id, name, lang)
    }

    /// Set (or clear, with an empty string) the folder's note
    /// （备注）. The content page's folder-flow header edits it in
    /// place; the sidebar tree does not surface it.
    pub fn set_folder_note(&self, id: &str, note: &str) -> SResult<()> {
        let n = self
            .conn
            .execute("UPDATE folders SET note=?2 WHERE id=?1", params![id, note])
            .map_err(db_err)?;
        if n == 0 {
            return Err("文件夹不存在".into());
        }
        Ok(())
    }

    /// Move a folder (sidebar drag-and-drop): reparent it and/or
    /// reorder it among its new siblings. `before_id` names the
    /// sibling it should sit in front of (None = last among the
    /// new siblings). Sibling order persists in the single global
    /// `sort` column: after the move the whole tree is renumbered
    /// along a depth-first walk, which is exactly the order
    /// list_folders returns and the client's walk reproduces, so
    /// every sibling group's relative order is preserved. Moving
    /// a folder under itself or one of its own descendants is
    /// refused (it would create a cycle). The move is confined
    /// to the folder's own sidebar scope (sidebar isolation,
    /// user ruling 2026-11-24): a parent or insert point from
    /// another surface's tree is refused, and the renumber walk
    /// touches only that scope's folders, so no other tree's
    /// order changes.
    pub fn move_folder(
        &self,
        id: &str,
        new_parent_id: Option<&str>,
        before_id: Option<&str>,
    ) -> SResult<()> {
        let all = self.list_folders()?;
        let Some(me) = all.iter().find(|f| f.id == id) else {
            return Err("文件夹不存在".into());
        };
        if let Some(p) = new_parent_id {
            if !all.iter().any(|f| f.id == p) {
                return Err("目标文件夹不存在".into());
            }
            if all.iter().find(|f| f.id == p).map(|f| f.scope.as_str())
                != Some(me.scope.as_str())
            {
                return Err("不能把文件夹移动到另一棵目录树下".into());
            }
            // Cycle guard: walk the parent chain up from the
            // proposed parent; meeting the folder itself means the
            // parent is the folder or one of its descendants.
            let mut cur = Some(p);
            while let Some(c) = cur {
                if c == id {
                    return Err("不能把文件夹移动到它自己或子文件夹下".into());
                }
                cur = all
                    .iter()
                    .find(|f| f.id == c)
                    .and_then(|f| f.parent_id.as_deref());
            }
        }
        if before_id == Some(id) {
            return Ok(()); // dropped in front of itself: no-op
        }
        if let Some(b) = before_id {
            if let Some(bf) = all.iter().find(|f| f.id == b) {
                if bf.scope != me.scope {
                    return Err("目标位置不在同一棵目录树内".into());
                }
            }
        }
        // Sibling lists keyed by parent id ("" = root), each in
        // current list order — this scope's folders only, so the
        // renumber below rewrites no other tree's sort values.
        let mut groups: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for f in all.iter().filter(|f| f.scope == me.scope) {
            groups
                .entry(f.parent_id.clone().unwrap_or_default())
                .or_default()
                .push(f.id.clone());
        }
        let old_key = me.parent_id.clone().unwrap_or_default();
        if let Some(list) = groups.get_mut(&old_key) {
            list.retain(|x| x != id);
        }
        let new_key = new_parent_id.unwrap_or("").to_string();
        let list = groups.entry(new_key).or_default();
        let pos = before_id
            .and_then(|b| list.iter().position(|x| x == b))
            .unwrap_or(list.len());
        list.insert(pos, id.to_string());
        // Depth-first renumber over the regrouped tree.
        fn walk(
            groups: &std::collections::HashMap<String, Vec<String>>,
            parent: &str,
            out: &mut Vec<String>,
        ) {
            if let Some(list) = groups.get(parent) {
                for fid in list {
                    out.push(fid.clone());
                    walk(groups, fid, out);
                }
            }
        }
        let mut order: Vec<String> = Vec::new();
        walk(&groups, "", &mut order);
        // Folders unreachable from the root (broken parent chain,
        // or a pre-isolation parent living in another scope) keep
        // their relative order at the end.
        for f in all.iter().filter(|f| f.scope == me.scope) {
            if !order.contains(&f.id) {
                order.push(f.id.clone());
            }
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        if me.parent_id.as_deref() != new_parent_id {
            tx.execute(
                "UPDATE folders SET parent_id=?2 WHERE id=?1",
                params![id, new_parent_id],
            )
            .map_err(db_err)?;
        }
        for (idx, fid) in order.iter().enumerate() {
            tx.execute(
                "UPDATE folders SET sort=?2 WHERE id=?1",
                params![fid, (idx + 1) as i64],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Set (or clear, with None) the folder's sidebar color: a
    /// "#RRGGBB" hex string from the client's preset palette.
    pub fn set_folder_color(&self, id: &str, color: Option<&str>) -> SResult<()> {
        let n = self
            .conn
            .execute(
                "UPDATE folders SET color=?2 WHERE id=?1",
                params![id, color],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("文件夹不存在".into());
        }
        Ok(())
    }

    /// Delete a folder, in the shape the user picks at delete
    /// time (user ruling 2026-11-24 — the client always offers
    /// both):
    ///
    /// - Lift: only this folder's row goes away. Its child
    ///   folders, canonical modules and canonical module
    ///   indexes are re-homed to the folder's parent; for a
    ///   root folder that means parent_id NULL / empty
    ///   folder_id (the canonical unfiled word) — the root
    ///   level, presented as 未分类. Showroom items follow
    ///   their index automatically (the plaza homes an item
    ///   by its index's folder), so nothing else needs to move.
    /// - Trash: the folder's whole subtree goes. Canonical
    ///   contents (retire batch 5): modules homed in
    ///   the subtree move into the module bin (`delete_module`
    ///   semantics — versions binned under one batch, fixed
    ///   entries converted; a module already binned stays as
    ///   it was). A Trash delete whose subtree holds a
    ///   canonical index refuses whole before writing
    ///   anything — kept whole by user ruling 2026-12-21
    ///   even now that indexes have a bin of their own:
    ///   the folder delete never bins an index as a side
    ///   effect, so the user lifts (只删除文件夹), moves
    ///   the index out, or deletes it into its own bin
    ///   first. Products homed in the subtree go behind
    ///   the trash overlay (kind=product, the product
    ///   wall delete's own shape) — they are contents
    ///   like any other, never merely unfiled. Then the
    ///   folder rows themselves are deleted. Trashed
    ///   overlay objects keep
    ///   their (now dangling) folder_id, exactly like the trash
    ///   overlay treats every other field — restoring one brings
    ///   it back folder-less, visible under 全部 / 未分类. A
    ///   binned module likewise keeps its folder_id; the
    ///   folder-delete undo re-files it into the restored
    ///   subtree.
    ///
    /// `deleted_by` lands on the trash rows in Trash mode (the
    /// server passes the caller's user id, the local store its
    /// owner's display name — the same values the two faces'
    /// single-item trash paths record).
    pub fn delete_folder(
        &self,
        id: &str,
        mode: FolderDeleteMode,
        deleted_by: &str,
    ) -> SResult<()> {
        let all = self.list_folders()?;
        let Some(me) = all.iter().find(|f| f.id == id) else {
            return Err("文件夹不存在".into());
        };
        let parent = me.parent_id.clone();
        match mode {
            FolderDeleteMode::Lift => {
                let tx = self.conn.unchecked_transaction().map_err(db_err)?;
                tx.execute(
                    "UPDATE folders SET parent_id=?2 WHERE parent_id=?1",
                    params![id, parent],
                )
                .map_err(db_err)?;
                // Products homed in the folder lift with the
                // other contents (products-scope folders hold
                // products the way content folders hold modules).
                tx.execute(
                    "UPDATE products SET folder_id=?2 WHERE folder_id=?1",
                    params![id, parent],
                )
                .map_err(db_err)?;
                // Canonical contents lift too (retire batch
                // 5): modules and module indexes re-home to
                // the parent folder, or unfile (empty
                // folder_id — the canonical unfiled word)
                // when the deleted folder was a root.
                let canon_parent = parent.clone().unwrap_or_default();
                tx.execute(
                    "UPDATE modules SET folder_id=?2 WHERE folder_id=?1",
                    params![id, canon_parent],
                )
                .map_err(db_err)?;
                tx.execute(
                    "UPDATE module_indexes SET folder_id=?2 WHERE folder_id=?1",
                    params![id, canon_parent],
                )
                .map_err(db_err)?;
                tx.execute("DELETE FROM folders WHERE id=?1", params![id])
                    .map_err(db_err)?;
                tx.commit().map_err(db_err)?;
            }
            FolderDeleteMode::Trash => {
                // The subtree: this folder plus every descendant.
                let mut subtree: Vec<String> = vec![id.to_string()];
                let mut grew = true;
                while grew {
                    grew = false;
                    for f in &all {
                        if let Some(p) = f.parent_id.as_deref() {
                            if subtree.iter().any(|x| x == p)
                                && !subtree.iter().any(|x| x == &f.id)
                            {
                                subtree.push(f.id.clone());
                                grew = true;
                            }
                        }
                    }
                }
                // Contents, gathered before the transaction:
                // (kind, object_id, title, origin) trash
                // overlay rows — the subtree's products, in
                // the product wall delete's shape (title =
                // product name, origin = 产品).
                let mut contents: Vec<(&str, String, String, String)> = Vec::new();
                for fid in &subtree {
                    let mut stmt = self
                        .conn
                        .prepare("SELECT id, name FROM products WHERE folder_id=?1")
                        .map_err(db_err)?;
                    let products = stmt
                        .query_map(params![fid], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                        })
                        .map_err(db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_err)?;
                    drop(stmt);
                    for (pid, name) in products {
                        contents.push(("product", pid, name, "产品".to_string()));
                    }
                }
                // Canonical contents (retire batch 5):
                // modules and module indexes homed in the
                // subtree, gathered with their home folders.
                // Modules already in the bin are named too —
                // the transaction leaves them binned as they
                // were, and the snapshot records that state
                // for the undo.
                let mut canon_modules: Vec<String> = Vec::new();
                let mut canon_index_ids: Vec<String> = Vec::new();
                for fid in &subtree {
                    let mut stmt = self
                        .conn
                        .prepare("SELECT id FROM modules WHERE folder_id=?1")
                        .map_err(db_err)?;
                    let modules = stmt
                        .query_map(params![fid], |r| r.get::<_, String>(0))
                        .map_err(db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_err)?;
                    drop(stmt);
                    canon_modules.extend(modules);
                    let mut stmt = self
                        .conn
                        .prepare("SELECT id FROM module_indexes WHERE folder_id=?1")
                        .map_err(db_err)?;
                    let indexes = stmt
                        .query_map(params![fid], |r| r.get::<_, String>(0))
                        .map_err(db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_err)?;
                    drop(stmt);
                    canon_index_ids.extend(indexes);
                }
                let tx = self.conn.unchecked_transaction().map_err(db_err)?;
                for id in &canon_index_ids {
                    if !crate::module_model::is_index_trashed(&tx,id).map_err(db_err)?{
                        crate::module_model::bin_index(&tx,id).map_err(db_err)?;
                    }
                }
                for mid in &canon_modules {
                    let binned: i64 = tx
                        .query_row(
                            "SELECT COUNT(*) FROM module_trash WHERE module_id=?1",
                            params![mid],
                            |r| r.get(0),
                        )
                        .map_err(db_err)?;
                    if binned == 0 {
                        crate::module_model::delete_module_in_tx(&tx, mid)
                            .map_err(db_err)?;
                    }
                }
                let now = now_ms();
                for (kind, oid, title, origin) in &contents {
                    // INSERT OR IGNORE mirrors trash_add's
                    // idempotence (UNIQUE(kind, object_id)): an
                    // object already in the trash keeps its
                    // original row.
                    tx.execute(
                        "INSERT OR IGNORE INTO trash_items(id, kind, object_id, title, origin, deleted_by, deleted_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                        params![new_id("trs"), kind, oid, title, origin, deleted_by, now],
                    )
                    .map_err(db_err)?;
                }
                // Products homed in the subtree went behind
                // the trash overlay above (contents rows);
                // their folder_id stays as the dangling home
                // every overlay object keeps, so a restore
                // brings the product back folder-less under
                // 全部 / 未分类， and the folder-delete undo
                // re-files it by restoring the folder.
                for fid in &subtree {
                    tx.execute("DELETE FROM folders WHERE id=?1", params![fid])
                        .map_err(db_err)?;
                }
                tx.commit().map_err(db_err)?;
            }
        }
        Ok(())
    }

    /// Designate (or clear, with None) the folder's main index. The
    /// caller validates that the index's home folder is this folder.
    pub fn set_folder_main_index(&self, folder_id: &str, index_id: Option<&str>) -> SResult<()> {
        // A binned index cannot take the seat (user ruling
        // 2026-12-21): the seat is a live reference, and
        // the bin move's guard would refuse it anyway.
        if let Some(index_id) = index_id {
            if crate::module_model::is_index_trashed(&self.conn, index_id)
                .map_err(db_err)?
            {
                return Err("索引已在回收站，不能设为主索引".into());
            }
        }
        let n = self
            .conn
            .execute(
                "UPDATE folders SET main_index_id=?2 WHERE id=?1",
                params![folder_id, index_id],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("文件夹不存在".into());
        }
        Ok(())
    }

    // ------------------------------------------------------------
    // Undo support for the non-page-reference operation classes
    // (line YS, rebuilding what ruling D4 retired with the old
    // Undo body): folder create / rename / move / delete and the
    // trash overlay batch. The client's application history
    // (page_history.rs) replays records through these primitives;
    // each one is the mechanical inverse (or guarded re-run) of a
    // forward operation above, ported from the retired
    // store_misc/undo.rs and re-checked against the CURRENT
    // forward operations — `delete_folder`'s product arms in
    // particular postdate the old snapshot, so the snapshot and
    // restore here cover them.
    // ------------------------------------------------------------

    /// Whether the object a trash row names still exists (the
    /// trash-undo guard: a purged object can never be
    /// un-deleted, so its batch refuses whole).
    fn object_exists_on(conn: &rusqlite::Connection, kind: &str, id: &str) -> SResult<bool> {
        let table = match kind {
            "showroom" => "showroom",
            "product" => "products",
            "module" => "modules",
            "module_index" => "module_indexes",
            other => return Err(format!("unknown trash kind: {other}")),
        };
        conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?1)"),
            params![id],
            |r| r.get(0),
        )
        .map_err(db_err)
    }

    /// Every folder's tree position within one sidebar scope
    /// (see FolderPosition).
    pub fn snapshot_folder_positions(&self, scope: &str) -> SResult<Vec<FolderPosition>> {
        Ok(self
            .list_folders_in(scope)?
            .into_iter()
            .map(|f| FolderPosition {
                id: f.id,
                parent_id: f.parent_id,
                sort: f.sort,
            })
            .collect())
    }

    /// Guarded restore of a folder-position snapshot (the
    /// inverse of a folder move): `expect` is the scope's
    /// post-operation image; a folder whose parent or seat
    /// moved since refuses the whole restore and writes
    /// nothing. Folders created or deleted since the snapshot
    /// are not compared.
    pub fn restore_folder_positions_checked(
        &self,
        rows: &[FolderPosition],
        expect: &[FolderPosition],
    ) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let mut stmt = tx
            .prepare("SELECT id, parent_id, sort FROM folders")
            .map_err(db_err)?;
        let current = stmt
            .query_map([], |r| {
                Ok(FolderPosition {
                    id: r.get(0)?,
                    parent_id: r.get(1)?,
                    sort: r.get(2)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        drop(stmt);
        let cur: std::collections::HashMap<&str, (Option<&str>, i64)> = current
            .iter()
            .map(|p| (p.id.as_str(), (p.parent_id.as_deref(), p.sort)))
            .collect();
        let mut diverged = 0usize;
        for e in expect {
            if let Some(c) = cur.get(e.id.as_str()) {
                if *c != (e.parent_id.as_deref(), e.sort) {
                    diverged += 1;
                }
            }
        }
        if diverged > 0 {
            return Err(format!(
                "文件夹位置已发生变化（{diverged} 个文件夹的位置不同），撤销已取消，以免覆盖新的排序"
            ));
        }
        for row in rows {
            tx.execute(
                "UPDATE folders SET parent_id=?2, sort=?3 WHERE id=?1",
                params![row.id, row.parent_id, row.sort],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Whether a folder still holds anything (child folders,
    /// canonical modules or canonical module indexes homed
    /// in it — retire batch 5) — the
    /// create-undo guard:
    /// un-creating a folder that has since gained content would
    /// have to move that content somewhere, which is a different
    /// operation than the undo of its creation.
    pub fn folder_has_contents(&self, id: &str) -> SResult<bool> {
        let n: i64 = self
            .conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM folders WHERE parent_id=?1) + (SELECT COUNT(*) FROM modules WHERE folder_id=?1) + (SELECT COUNT(*) FROM module_indexes WHERE folder_id=?1)",
                params![id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(n > 0)
    }

    pub fn snapshot_folder_row(&self, id: &str) -> SResult<Option<FolderRec>> {
        Ok(self.list_folders()?.into_iter().find(|f| f.id == id))
    }

    /// Re-insert one folder row verbatim (the redo of a folder
    /// creation the undo deleted; also the folder-delete
    /// restore's row arm): the recorded id must still be free
    /// and the recorded parent must still exist — a collision
    /// or a dangling parent refuses rather than resurrecting
    /// the folder into a different tree than the one it was
    /// created in.
    pub fn restore_folder_row(&self, f: &FolderRec) -> SResult<()> {
        let exists: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM folders WHERE id=?1",
                params![f.id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if exists > 0 {
            return Err("该文件夹已被重新创建，无法重做新建".into());
        }
        if let Some(p) = &f.parent_id {
            let parent_exists: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM folders WHERE id=?1",
                    params![p],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if parent_exists == 0 {
                return Err("父文件夹已不存在，无法重做新建".into());
            }
        }
        self.conn
            .execute(
                "INSERT INTO folders(id, name, parent_id, sort, main_index_id, scope, color, note, origin, dept_id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![
                    f.id,
                    f.name,
                    f.parent_id,
                    f.sort,
                    f.main_index_id,
                    f.scope,
                    f.color,
                    f.note,
                    f.origin,
                    f.dept_id
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// The pre-image of a `delete_folder` call (see
    /// FolderDeleteSnapshot), gathered with the same walks
    /// `delete_folder` performs — read-only, so taking the
    /// snapshot never disturbs the delete that follows it.
    pub fn snapshot_folder_delete(
        &self,
        id: &str,
        mode: FolderDeleteMode,
    ) -> SResult<FolderDeleteSnapshot> {
        let all = self.list_folders()?;
        let Some(root) = all.iter().find(|f| f.id == id) else {
            return Err("文件夹不存在".into());
        };
        let root = root.clone();
        match mode {
            FolderDeleteMode::Lift => {
                let lifted_children = all
                    .iter()
                    .filter(|f| f.parent_id.as_deref() == Some(id))
                    .map(|f| f.id.clone())
                    .collect();
                let mut stmt = self
                    .conn
                    .prepare("SELECT id FROM products WHERE folder_id=?1")
                    .map_err(db_err)?;
                let lifted_products = stmt
                    .query_map(params![id], |r| r.get::<_, String>(0))
                    .map_err(db_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(db_err)?;
                drop(stmt);
                // Canonical contents homed in the folder
                // lift with the rest (retire batch 5).
                let mut stmt = self
                    .conn
                    .prepare("SELECT id FROM modules WHERE folder_id=?1")
                    .map_err(db_err)?;
                let lifted_modules = stmt
                    .query_map(params![id], |r| r.get::<_, String>(0))
                    .map_err(db_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(db_err)?;
                drop(stmt);
                let mut stmt = self
                    .conn
                    .prepare("SELECT id FROM module_indexes WHERE folder_id=?1")
                    .map_err(db_err)?;
                let lifted_module_indexes = stmt
                    .query_map(params![id], |r| r.get::<_, String>(0))
                    .map_err(db_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(db_err)?;
                drop(stmt);
                Ok(FolderDeleteSnapshot {
                    trash_mode: false,
                    root,
                    subtree: Vec::new(),
                    lifted_children,
                    contents: Vec::new(),
                    lifted_products,
                    unfiled_products: Vec::new(),
                    lifted_modules,
                    lifted_module_indexes,
                })
            }
            FolderDeleteMode::Trash => {
                // The subtree walk, delete_folder's own: this
                // folder plus every descendant, breadth by
                // repeated passes over the folder list.
                let mut subtree_ids: Vec<String> = vec![id.to_string()];
                let mut grew = true;
                while grew {
                    grew = false;
                    for f in &all {
                        if let Some(p) = f.parent_id.as_deref() {
                            if subtree_ids.iter().any(|x| x == p)
                                && !subtree_ids.iter().any(|x| x == &f.id)
                            {
                                subtree_ids.push(f.id.clone());
                                grew = true;
                            }
                        }
                    }
                }
                let subtree: Vec<FolderRec> = subtree_ids
                    .iter()
                    .skip(1)
                    .filter_map(|fid| all.iter().find(|f| &f.id == fid).cloned())
                    .collect();
                let mut contents: Vec<FolderTrashContent> = Vec::new();
                // Contents, gathered as delete_folder
                // gathers them: canonical modules
                // (had_trash_row = already binned before
                // the delete) and, below, the subtree's
                // products behind the overlay. Indexes are
                // NOT recorded: delete_folder refuses Trash
                // whole while one sits in the subtree (user
                // rulings 2026-12-20 / 2026-12-21, guard kept
                // whole), so a
                // completed Trash delete never took an index
                // — or a showroom item anchored on one — and
                // the undo pre-image must not claim it did.
                for fid in &subtree_ids {
                    let mut stmt = self
                        .conn
                        .prepare("SELECT id, name FROM modules WHERE folder_id=?1")
                        .map_err(db_err)?;
                    let modules = stmt
                        .query_map(params![fid], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                        })
                        .map_err(db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_err)?;
                    drop(stmt);
                    for (mid, name) in modules {
                        let binned: i64 = self
                            .conn
                            .query_row(
                                "SELECT COUNT(*) FROM module_trash WHERE module_id=?1",
                                params![mid],
                                |r| r.get(0),
                            )
                            .map_err(db_err)?;
                        contents.push(FolderTrashContent {
                            kind: "module".into(),
                            object_id: mid,
                            title: name,
                            had_trash_row: binned > 0,
                            home_folder_id: fid.clone(),
                        });
                    }
                }
                // Products homed in the subtree go behind
                // the trash overlay with the delete (kind=
                // product): record each with its home and
                // whether an overlay row already stood (that
                // row is the product's own earlier delete,
                // not this one's — the undo leaves it).
                for fid in &subtree_ids {
                    let mut stmt = self
                        .conn
                        .prepare("SELECT id, name FROM products WHERE folder_id=?1")
                        .map_err(db_err)?;
                    let products = stmt
                        .query_map(params![fid], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                        })
                        .map_err(db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_err)?;
                    drop(stmt);
                    for (pid, name) in products {
                        let had_trash_row: i64 = self
                            .conn
                            .query_row(
                                "SELECT COUNT(*) FROM trash_items WHERE kind='product' AND object_id=?1",
                                params![pid],
                                |r| r.get(0),
                            )
                            .map_err(db_err)?;
                        contents.push(FolderTrashContent {
                            kind: "product".into(),
                            object_id: pid,
                            title: name,
                            had_trash_row: had_trash_row > 0,
                            home_folder_id: fid.clone(),
                        });
                    }
                }
                for fid in &subtree_ids {
                    let mut stmt=self.conn.prepare("SELECT id,name FROM module_indexes WHERE folder_id=?1").map_err(db_err)?;
                    let rows=stmt.query_map([fid],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).map_err(db_err)?;
                    for row in rows{
                        let (id,title)=row.map_err(db_err)?;
                        contents.push(FolderTrashContent{
                            kind:"module_index".into(),title,home_folder_id:fid.clone(),
                            had_trash_row:crate::module_model::is_index_trashed(&self.conn,&id).map_err(db_err)?,object_id:id,
                        });
                    }
                }
                let unfiled_products: Vec<(String, String)> = Vec::new();
                Ok(FolderDeleteSnapshot {
                    trash_mode: true,
                    root,
                    subtree,
                    lifted_children: Vec::new(),
                    contents,
                    lifted_products: Vec::new(),
                    unfiled_products,
                    lifted_modules: Vec::new(),
                    lifted_module_indexes: Vec::new(),
                })
            }
        }
    }

    /// Undo a folder delete from its pre-image snapshot: the
    /// folder rows come back verbatim, then the delete's own
    /// writes reverse — Lift mode takes its lifted children /
    /// products / canonical modules / canonical indexes back
    /// from the parent they were
    /// lifted to (guarded on each still sitting there), Trash
    /// mode drops the trash overlay rows the delete created
    /// (rows that predated the delete stay), restores the
    /// canonical modules the delete binned (`restore_module`
    /// semantics; modules binned before the delete stay
    /// binned and are only re-filed); products the delete
    /// put behind the overlay come back with their rows
    /// dropped, re-filed by the restored folder itself.
    /// Indexes
    /// never ride a Trash snapshot (delete_folder refuses
    /// Trash whole while one sits in the subtree), so the
    /// restore has no index arm at all.
    pub fn restore_folder_delete(&self, snap: &FolderDeleteSnapshot) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for f in std::iter::once(&snap.root).chain(snap.subtree.iter()) {
            let exists: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM folders WHERE id=?1",
                    params![f.id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if exists > 0 {
                return Err("该文件夹已被重新创建，无法撤回删除".into());
            }
        }
        if snap.trash_mode {
            for c in &snap.contents {
                if !Self::object_exists_on(&tx, &c.kind, &c.object_id)? {
                    return Err(format!(
                        "「{}」已被彻底删除，无法撤回删除文件夹",
                        if c.title.is_empty() {
                            c.object_id.clone()
                        } else {
                            c.title.clone()
                        }
                    ));
                }
            }
        }
        for f in std::iter::once(&snap.root).chain(snap.subtree.iter()) {
            tx.execute(
                "INSERT INTO folders(id, name, parent_id, sort, main_index_id, scope, color, note, origin, dept_id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![
                    f.id,
                    f.name,
                    f.parent_id,
                    f.sort,
                    f.main_index_id,
                    f.scope,
                    f.color,
                    f.note,
                    f.origin,
                    f.dept_id
                ],
            )
            .map_err(db_err)?;
        }
        if snap.trash_mode {
            for c in &snap.contents {
                if c.kind=="module_index" {
                    if !c.had_trash_row && crate::module_model::is_index_trashed(&tx,&c.object_id).map_err(db_err)?{
                        crate::module_model::restore_index(&tx,&c.object_id).map_err(db_err)?;
                    }
                    continue
                }
                if c.kind == "module" {
                    // A module the delete binned comes back
                    // through restore_module; one binned
                    // before the delete stays binned. Either
                    // way it is re-filed into its restored
                    // home folder.
                    if !c.had_trash_row {
                        crate::module_model::restore_module_in_tx(
                            &tx,
                            &c.object_id,
                        )
                        .map_err(db_err)?;
                    }
                    if !c.home_folder_id.is_empty() {
                        tx.execute(
                            "UPDATE modules SET folder_id=?2 WHERE id=?1",
                            params![c.object_id, c.home_folder_id],
                        )
                        .map_err(db_err)?;
                    }
                    continue;
                }
                if c.had_trash_row {
                    continue;
                }
                // A row already gone was restored by hand in
                // the meantime; the DELETE simply finds nothing.
                tx.execute(
                    "DELETE FROM trash_items WHERE kind=?1 AND object_id=?2",
                    params![c.kind, c.object_id],
                )
                .map_err(db_err)?;
            }
            for (pid, home) in &snap.unfiled_products {
                tx.execute(
                    "UPDATE products SET folder_id=?2 WHERE id=?1 AND folder_id IS NULL",
                    params![pid, home],
                )
                .map_err(db_err)?;
            }
        } else {
            let lift_to = snap.root.parent_id.clone();
            for child in &snap.lifted_children {
                tx.execute(
                    "UPDATE folders SET parent_id=?2 WHERE id=?1 AND parent_id IS ?3",
                    params![child, snap.root.id, lift_to],
                )
                .map_err(db_err)?;
            }
            for pid in &snap.lifted_products {
                tx.execute(
                    "UPDATE products SET folder_id=?2 WHERE id=?1 AND folder_id IS ?3",
                    params![pid, snap.root.id, lift_to],
                )
                .map_err(db_err)?;
            }
            // Canonical lifted contents sit at the parent
            // folder id, or unfiled (empty) at the root —
            // the guard names that exact seat.
            let canon_lift_to = lift_to.clone().unwrap_or_default();
            for mid in &snap.lifted_modules {
                tx.execute(
                    "UPDATE modules SET folder_id=?2 WHERE id=?1 AND folder_id=?3",
                    params![mid, snap.root.id, canon_lift_to],
                )
                .map_err(db_err)?;
            }
            for xid in &snap.lifted_module_indexes {
                tx.execute(
                    "UPDATE module_indexes SET folder_id=?2 WHERE id=?1 AND folder_id=?3",
                    params![xid, snap.root.id, canon_lift_to],
                )
                .map_err(db_err)?;
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Redo a folder delete `restore_folder_delete` reversed:
    /// re-run the delete the snapshot describes — same root,
    /// same mode — against the CURRENT tree, and return the
    /// fresh pre-image the delete actually consumed (the
    /// redo's counter-entry names that one, so an undo of the
    /// redo restores what the redo really took, including
    /// anything homed into the folder after the original
    /// undo). The snapshot is re-taken with
    /// `snapshot_folder_delete`'s own walk and the delete runs
    /// through `delete_folder` itself, so the redo can never
    /// diverge from the forward operation's semantics. The
    /// root must still exist; a root deleted again by hand in
    /// the meantime refuses.
    pub fn redo_folder_delete(
        &self,
        snap: &FolderDeleteSnapshot,
        deleted_by: &str,
    ) -> SResult<FolderDeleteSnapshot> {
        if self.snapshot_folder_row(&snap.root.id)?.is_none() {
            return Err("文件夹已不存在，无法重做删除".into());
        }
        let mode = if snap.trash_mode {
            FolderDeleteMode::Trash
        } else {
            FolderDeleteMode::Lift
        };
        let fresh = self.snapshot_folder_delete(&snap.root.id, mode)?;
        self.delete_folder(&snap.root.id, mode, deleted_by)?;
        Ok(fresh)
    }

    /// Undo a batch of trash operations (the inverse of the
    /// deletes that wrote the recorded overlay rows): drop
    /// exactly those rows. Guards, all before any write: a row
    /// whose object was purged meanwhile refuses the whole
    /// batch; an object re-trashed by a later delete refuses
    /// (that delete owns its state now); an object already
    /// restored by hand reads as done, not as an error.
    pub fn undo_trash_restore(&self, rows: &[TrashRec]) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for row in rows {
            let by_id: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM trash_items WHERE id=?1",
                    params![row.id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if by_id > 0 {
                tx.execute("DELETE FROM trash_items WHERE id=?1", params![row.id])
                    .map_err(db_err)?;
                continue;
            }
            if !Self::object_exists_on(&tx, &row.kind, &row.object_id)? {
                return Err(format!(
                    "「{}」已被彻底删除，无法撤回",
                    if row.title.is_empty() {
                        row.object_id.clone()
                    } else {
                        row.title.clone()
                    }
                ));
            }
            let replaced: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM trash_items WHERE kind=?1 AND object_id=?2",
                    params![row.kind, row.object_id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if replaced > 0 {
                return Err(format!(
                    "「{}」已被再次移入回收站，无法撤回此前的删除",
                    if row.title.is_empty() {
                        row.object_id.clone()
                    } else {
                        row.title.clone()
                    }
                ));
            }
            // Object visible, no row: restored by hand already.
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Redo a batch of trash operations `undo_trash_restore`
    /// reversed: re-apply the overlay rows for the recorded
    /// (kind, object) pairs — fresh row ids and a fresh
    /// deletion time, title / origin / deleted_by carried
    /// from the rows the undo dropped — and return the new
    /// rows (the redo's own counter-entry names exactly
    /// them). Guards, all before any write: every object must
    /// still exist (a purged object refuses the whole batch
    /// rather than re-trashing a subset) and no object may
    /// already sit behind the overlay (a later delete owns
    /// its state now). The retired implementation also
    /// refused a version pinned live by a showroom item; that
    /// guard read the showroom_pins table, dropped with the
    /// old model — the canonical pin board is a different
    /// mechanism and `trash_add` itself carries no such guard
    /// today, so the redo does not invent one.
    pub fn redo_trash_apply(&self, rows: &[TrashRec]) -> SResult<Vec<TrashRec>> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for row in rows {
            let title = if row.title.is_empty() {
                row.object_id.clone()
            } else {
                row.title.clone()
            };
            if !Self::object_exists_on(&tx, &row.kind, &row.object_id)? {
                return Err(format!("「{title}」已被彻底删除，无法重做删除"));
            }
            let existing: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM trash_items WHERE kind=?1 AND object_id=?2",
                    params![row.kind, row.object_id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if existing > 0 {
                return Err(format!(
                    "「{title}」已被再次移入回收站，无法重做此前的删除"
                ));
            }
        }
        let mut fresh: Vec<TrashRec> = Vec::with_capacity(rows.len());
        for row in rows {
            let rec = TrashRec {
                id: new_id("trs"),
                kind: row.kind.clone(),
                object_id: row.object_id.clone(),
                title: row.title.clone(),
                origin: row.origin.clone(),
                deleted_by: row.deleted_by.clone(),
                deleted_ms: now_ms(),
            };
            tx.execute(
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
            fresh.push(rec);
        }
        tx.commit().map_err(db_err)?;
        Ok(fresh)
    }

    pub fn create_group(&self, name: &str) -> SResult<GroupRec> {
        let id = new_id("grp");
        self.conn
            .execute(
                "INSERT INTO groups_tbl(id, name) VALUES(?1,?2)",
                params![id, name],
            )
            .map_err(db_err)?;
        Ok(GroupRec {
            id,
            name: name.into(),
        })
    }

    pub fn list_groups(&self) -> SResult<Vec<GroupRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name FROM groups_tbl ORDER BY name")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(GroupRec {
                    id: r.get(0)?,
                    name: r.get(1)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn add_grant(
        &self,
        group_id: &str,
        subject_type: &str,
        subject_id: &str,
        capability: &str,
    ) -> SResult<GrantRec> {
        let id = new_id("grt");
        self.conn
            .execute(
                "INSERT INTO group_grants(id, group_id, subject_type, subject_id, capability) VALUES(?1,?2,?3,?4,?5)",
                params![id, group_id, subject_type, subject_id, capability],
            )
            .map_err(db_err)?;
        Ok(GrantRec {
            id,
            group_id: group_id.into(),
            subject_type: subject_type.into(),
            subject_id: subject_id.into(),
            capability: capability.into(),
        })
    }

    pub fn list_grants(&self) -> SResult<Vec<GrantRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, group_id, subject_type, subject_id, capability FROM group_grants")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(GrantRec {
                    id: r.get(0)?,
                    group_id: r.get(1)?,
                    subject_type: r.get(2)?,
                    subject_id: r.get(3)?,
                    capability: r.get(4)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// The group with this name, created when missing — the
    /// check AND the create inside one BEGIN IMMEDIATE
    /// (multi-open §4.4): two clients opening one fresh library
    /// in the same moment must not mint two same-named groups
    /// (the client's 「本机」 default group is the caller this
    /// exists for). The write lock is taken before the re-check,
    /// so the loser waits (busy_timeout) and then finds the
    /// winner's group already in place.
    pub fn ensure_group_by_name(&self, name: &str) -> SResult<GroupRec> {
        // Perf P1 (cold start): the standing-library fast
        // path is one targeted read — no write lock, no
        // full group list. Only a miss takes the BEGIN
        // IMMEDIATE check-then-create below, whose
        // re-check inside the write transaction is what
        // keeps two clients seeding one fresh library on
        // ONE group (multi-open §4.4).
        match self.conn.query_row(
            "SELECT id, name FROM groups_tbl WHERE name=?1 ORDER BY name LIMIT 1",
            params![name],
            |r| {
                Ok(GroupRec {
                    id: r.get(0)?,
                    name: r.get(1)?,
                })
            },
        ) {
            Ok(g) => return Ok(g),
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(db_err(e)),
        }
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(db_err)?;
        let found = (|| -> SResult<GroupRec> {
            match self.list_groups()?.into_iter().find(|g| g.name == name) {
                Some(g) => Ok(g),
                None => self.create_group(name),
            }
        })();
        match found {
            Ok(g) => match self.conn.execute_batch("COMMIT") {
                Ok(()) => Ok(g),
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

    /// Grant a capability when the subject does not hold it
    /// yet (multi-open §4.4): the same BEGIN IMMEDIATE
    /// check-then-write as `ensure_group_by_name`, so two
    /// clients seeding one library cannot stack duplicate
    /// grant rows. Idempotent — an existing grant is left
    /// exactly as it is.
    pub fn ensure_grant(
        &self,
        group_id: &str,
        subject_type: &str,
        subject_id: &str,
        capability: &str,
    ) -> SResult<()> {
        // Perf P1 (cold start): same fast path as
        // ensure_group_by_name — a targeted EXISTS read
        // when the grant already stands (four of these
        // run on every library open), and the BEGIN
        // IMMEDIATE check-then-write only on a miss.
        let has: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM group_grants WHERE group_id=?1 AND subject_type=?2 AND subject_id=?3 AND capability=?4)",
                params![group_id, subject_type, subject_id, capability],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n != 0)
            .map_err(db_err)?;
        if has {
            return Ok(());
        }
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(db_err)?;
        let done = (|| -> SResult<()> {
            let has = self.list_grants()?.iter().any(|g| {
                g.group_id == group_id
                    && g.subject_type == subject_type
                    && g.subject_id == subject_id
                    && g.capability == capability
            });
            if !has {
                self.add_grant(group_id, subject_type, subject_id, capability)?;
            }
            Ok(())
        })();
        match done {
            Ok(()) => match self.conn.execute_batch("COMMIT") {
                Ok(()) => Ok(()),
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

    /// Capabilities a user holds on a group (super admin: all).
    pub fn capabilities(&self, user: &UserRec, group_id: &str) -> SResult<HashSet<String>> {
        if user.role == "super" {
            return Ok(["view", "use", "publish", "manage"]
                .iter()
                .map(|s| s.to_string())
                .collect());
        }
        let mut dept_subjects: HashSet<String> = HashSet::new();
        for d in self.user_dept_ids(&user.id)? {
            for anc in self.dept_chain_up(&d)? {
                dept_subjects.insert(anc);
            }
        }
        let mut caps = HashSet::new();
        for g in self.list_grants()? {
            if g.group_id != group_id {
                continue;
            }
            let hit = (g.subject_type == "user" && g.subject_id == user.id)
                || (g.subject_type == "dept" && dept_subjects.contains(&g.subject_id));
            if hit {
                caps.insert(g.capability);
            }
        }
        Ok(caps)
    }

    /// Groups the user can see at all; None = unrestricted (super admin).
    pub fn visible_groups(&self, user: &UserRec) -> SResult<Option<HashSet<String>>> {
        if user.role == "super" {
            return Ok(None);
        }
        let mut out = HashSet::new();
        for g in self.list_groups()? {
            if !self.capabilities(user, &g.id)?.is_empty() {
                out.insert(g.id);
            }
        }
        Ok(Some(out))
    }

    pub fn can_see_group(&self, user: &UserRec, group_id: &str) -> SResult<bool> {
        match self.visible_groups(user)? {
            None => Ok(true),
            Some(set) => Ok(set.contains(group_id)),
        }
    }
}

#[cfg(test)]
mod folder_trash_product_tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn store() -> (Store, PathBuf) {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-folder-trash-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        (Store::open(&root).unwrap(), root)
    }

    #[test]
    fn folder_trash_delete_bins_subtree_products_and_undo_restores() {
        let (store, root) = store();
        let folder = store
            .create_folder("产品夹", None, "products", None)
            .unwrap();
        let child = store
            .create_folder("子夹", Some(&folder.id), "products", None)
            .unwrap();
        let kept = store
            .create_product("储能柜", "", "personal", "alice", Some(&child.id))
            .unwrap();
        let already = store
            .create_product("旧产品", "", "personal", "alice", Some(&folder.id))
            .unwrap();
        // One product was deleted on its own before the
        // folder delete: its overlay row is its own, and
        // neither the delete nor the undo may adopt it.
        store
            .trash_add("product", &already.id, &already.name, "产品", "alice")
            .unwrap();

        let snap = store
            .snapshot_folder_delete(&folder.id, FolderDeleteMode::Trash)
            .unwrap();
        store
            .delete_folder(&folder.id, FolderDeleteMode::Trash, "alice")
            .unwrap();

        // Both products sit behind the overlay now, in the
        // product wall delete's shape; neither lists.
        let trash = store.trash_list().unwrap();
        let row = trash
            .iter()
            .find(|r| r.kind == "product" && r.object_id == kept.id)
            .expect("subtree product trashed with the folder");
        assert_eq!(row.title, "储能柜");
        assert_eq!(row.origin, "产品");
        assert_eq!(row.deleted_by, "alice");
        assert!(store
            .list_products()
            .unwrap()
            .iter()
            .all(|p| p.id != kept.id && p.id != already.id));
        // The product row itself is untouched, home kept as
        // the dangling folder_id every overlay object keeps.
        assert_eq!(
            store.get_product(&kept.id).unwrap().folder_id.as_deref(),
            Some(child.id.as_str())
        );

        // Undo: folders back, the folder delete's own
        // overlay row dropped, the product re-filed by the
        // restored folder; the earlier delete's row stays.
        store.restore_folder_delete(&snap).unwrap();
        assert!(store
            .list_products()
            .unwrap()
            .iter()
            .any(|p| p.id == kept.id));
        assert_eq!(
            store.get_product(&kept.id).unwrap().folder_id.as_deref(),
            Some(child.id.as_str())
        );
        let trash = store.trash_list().unwrap();
        assert!(trash
            .iter()
            .all(|r| !(r.kind == "product" && r.object_id == kept.id)));
        assert!(trash
            .iter()
            .any(|r| r.kind == "product" && r.object_id == already.id));

        // Redo re-runs the delete: the product bins again.
        let fresh = store.redo_folder_delete(&snap, "alice").unwrap();
        assert!(store
            .trash_list()
            .unwrap()
            .iter()
            .any(|r| r.kind == "product" && r.object_id == kept.id));
        store.restore_folder_delete(&fresh).unwrap();
        assert!(store
            .list_products()
            .unwrap()
            .iter()
            .any(|p| p.id == kept.id));

        let _ = std::fs::remove_dir_all(&root);
    }
}
