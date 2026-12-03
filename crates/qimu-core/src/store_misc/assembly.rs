//! Saved assemblies: named sets of index entries stored per
//! user (the assembly face of the showroom flow).

use crate::auth::{new_id, now_ms};
use crate::model::IndexEntry;
use crate::store::*;
use rusqlite::{params, OptionalExtension};

impl Store {
    pub fn save_assembly(
        &self,
        user_id: &str,
        name: &str,
        entries: &[IndexEntry],
    ) -> SResult<String> {
        let id = new_id("asm");
        self.conn
            .execute(
                "INSERT INTO assemblies(id, user_id, name, entries_json, created_ms) VALUES(?1,?2,?3,?4,?5)",
                params![
                    id,
                    user_id,
                    name,
                    serde_json::to_string(entries).unwrap_or_default(),
                    now_ms()
                ],
            )
            .map_err(db_err)?;
        Ok(id)
    }

    pub fn list_assemblies(&self, user_id: &str) -> SResult<Vec<serde_json::Value>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, entries_json, created_ms FROM assemblies WHERE user_id=?1 ORDER BY created_ms DESC")
            .map_err(db_err)?;
        let raw = stmt
            .query_map(params![user_id], |r| {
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
        drop(stmt);
        // The cover is resolved after the statement is dropped:
        // it reads other tables through the same connection.
        let rows = raw
            .into_iter()
            .map(|(id, name, entries_json, created_ms)| {
                let entries = serde_json::from_str::<Vec<IndexEntry>>(&entries_json)
                    .unwrap_or_default();
                // Cover (three-wall card unification, user ruling
                // 2026-11-28): the first entry's resolved version
                // id — the client feeds it to the same thumbnail
                // machinery every other wall's cover uses. Empty
                // when no entry resolves.
                let cover = entries
                    .first()
                    .and_then(|e| self.resolve_entry_version(e).ok().flatten())
                    .map(|v| v.id)
                    .unwrap_or_default();
                serde_json::json!({
                    "id": id,
                    "name": name,
                    "entry_count": entries.len(),
                    "created_ms": created_ms,
                    "cover": cover,
                })
            })
            .collect();
        Ok(rows)
    }

    /// Who owns an assembly (audit H3): the export door checks
    /// ownership before resolving a single entry, so one member's
    /// saved assembly can never be exported under another's
    /// session. None when the assembly does not exist.
    pub fn assembly_owner(&self, id: &str) -> SResult<Option<String>> {
        let owner = self
            .conn
            .query_row(
                "SELECT user_id FROM assemblies WHERE id=?1",
                params![id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(owner)
    }

    pub fn assembly_entries(&self, id: &str) -> SResult<Vec<IndexEntry>> {
        let json: String = self
            .conn
            .query_row(
                "SELECT entries_json FROM assemblies WHERE id=?1",
                params![id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(serde_json::from_str(&json).unwrap_or_default())
    }
}
