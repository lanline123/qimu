//! Custom groups (user-built share targets) and department
//! reachability checks.

use crate::auth::{new_id, now_ms};
use crate::store::*;
use rusqlite::{params, OptionalExtension};

impl Store {
    // ---------- profiles & settings ----------

    // ---------- custom groups / shares / library (§3.17, §7.7) ----------

    /// Is `dept_id` the department `ancestor_id` itself or one of its
    /// descendants? (Department shares reach sub-departments and people
    /// who join them later.)
    pub fn dept_within(&self, dept_id: &str, ancestor_id: &str) -> SResult<bool> {
        let mut cur = Some(dept_id.to_string());
        for _ in 0..64 {
            match cur {
                None => return Ok(false),
                Some(ref d) if d == ancestor_id => return Ok(true),
                Some(d) => {
                    cur = self
                        .conn
                        .query_row(
                            "SELECT parent_id FROM departments WHERE id=?1",
                            params![d],
                            |r| r.get::<_, Option<String>>(0),
                        )
                        .optional()
                        .map_err(db_err)?
                        .flatten();
                }
            }
        }
        Ok(false)
    }

    pub fn create_custom_group(&self, owner_id: &str, name: &str) -> SResult<String> {
        let id = new_id("cgrp");
        self.conn
            .execute(
                "INSERT INTO custom_groups(id, name, owner_id, created_ms) VALUES(?1,?2,?3,?4)",
                params![id, name, owner_id, now_ms()],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT OR IGNORE INTO custom_group_members(group_id, user_id) VALUES(?1,?2)",
                params![id, owner_id],
            )
            .map_err(db_err)?;
        Ok(id)
    }

    pub fn custom_group(&self, id: &str) -> SResult<Option<(String, String)>> {
        // (name, owner_id)
        let row = self
            .conn
            .query_row(
                "SELECT name, owner_id FROM custom_groups WHERE id=?1",
                params![id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(db_err)?;
        Ok(row)
    }

    pub fn custom_group_members(&self, group_id: &str) -> SResult<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT user_id FROM custom_group_members WHERE group_id=?1")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![group_id], |r| r.get::<_, String>(0))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn add_custom_group_member(&self, group_id: &str, user_id: &str) -> SResult<()> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO custom_group_members(group_id, user_id) VALUES(?1,?2)",
                params![group_id, user_id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn remove_custom_group_member(&self, group_id: &str, user_id: &str) -> SResult<()> {
        self.conn
            .execute(
                "DELETE FROM custom_group_members WHERE group_id=?1 AND user_id=?2",
                params![group_id, user_id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Custom groups the user owns or belongs to, as JSON with members.
    pub fn list_custom_groups_for(&self, user_id: &str) -> SResult<Vec<serde_json::Value>> {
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
            .prepare("SELECT id, name, owner_id, created_ms FROM custom_groups ORDER BY created_ms")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let mut out = Vec::new();
        for (id, name, owner_id, created_ms) in rows {
            let members = self.custom_group_members(&id)?;
            if owner_id != user_id && !members.iter().any(|m| m == user_id) {
                continue;
            }
            out.push(serde_json::json!({
                "id": id, "name": name, "owner_id": owner_id,
                "owner_name": name_of(&owner_id), "created_ms": created_ms,
                "members": members.iter().map(|m| serde_json::json!({
                    "user_id": m, "name": name_of(m),
                })).collect::<Vec<_>>(),
            }));
        }
        Ok(out)
    }
}
