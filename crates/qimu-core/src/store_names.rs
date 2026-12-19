//! Per-language object names (user ruling 2026-12-04): an
//! object's name is not one string but one per content
//! language, stored in the `object_names` table keyed by
//! (kind, object_id, lang). The object's standing base
//! column (showroom.title / folders.name) remains the
//! first-language presentation:
//! writing the first language syncs the base column, and
//! reading a language with no slot falls back to the first
//! language's slot and then to the base column, so stock
//! rows that predate this table keep presenting exactly as
//! before.

use crate::auth::now_ms;
use crate::store::*;
use rusqlite::{params, OptionalExtension};

impl Store {
    /// The first configured content-language code — the
    /// global language priority's head. Falls back to "zh"
    /// when no language list is configured.
    pub fn first_lang_code(&self) -> String {
        self.configured_lang_codes()
            .into_iter()
            .next()
            .unwrap_or_else(|| "zh".to_string())
    }

    /// The object's base-column name (its first-language
    /// standing name), or None when the object does not
    /// exist. Unknown kinds read as absent.
    pub(crate) fn object_base_name(&self, kind: &str, object_id: &str) -> SResult<Option<String>> {
        let sql = match kind {
            "showroom" => "SELECT title FROM showroom WHERE id=?1",
            "folder" => "SELECT name FROM folders WHERE id=?1",
            _ => return Ok(None),
        };
        self.conn
            .query_row(sql, params![object_id], |r| r.get::<_, String>(0))
            .optional()
            .map_err(db_err)
    }

    /// Write the base column directly (the first-language
    /// sync target of `set_object_name`).
    fn set_object_base_name(&self, kind: &str, object_id: &str, name: &str) -> SResult<()> {
        let sql = match kind {
            "showroom" => "UPDATE showroom SET title=?2 WHERE id=?1",
            "folder" => "UPDATE folders SET name=?2 WHERE id=?1",
            _ => return Ok(()),
        };
        self.conn
            .execute(sql, params![object_id, name])
            .map_err(db_err)?;
        Ok(())
    }

    /// One language slot of an object, if it was ever written.
    fn object_name_slot(&self, kind: &str, object_id: &str, lang: &str) -> SResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT name FROM object_names WHERE kind=?1 AND object_id=?2 AND lang=?3",
                params![kind, object_id, lang],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(db_err)
    }

    /// Upsert one language slot of an object.
    pub(crate) fn upsert_object_name_slot(
        &self,
        kind: &str,
        object_id: &str,
        lang: &str,
        name: &str,
    ) -> SResult<()> {
        self.conn
            .execute(
                "INSERT INTO object_names(kind, object_id, lang, name, updated_ms) VALUES(?1,?2,?3,?4,?5) \
                 ON CONFLICT(kind, object_id, lang) DO UPDATE SET name=excluded.name, updated_ms=excluded.updated_ms",
                params![kind, object_id, lang, name, now_ms()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Every language slot of an object as a lang -> name map
    /// (empty when the object carries no per-language names).
    pub fn object_names_map(
        &self,
        kind: &str,
        object_id: &str,
    ) -> SResult<serde_json::Map<String, serde_json::Value>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT lang, name FROM object_names WHERE kind=?1 AND object_id=?2 ORDER BY lang",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![kind, object_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let mut map = serde_json::Map::new();
        for (lang, name) in rows {
            map.insert(lang, serde_json::Value::String(name));
        }
        Ok(map)
    }

    /// Every language slot of MANY objects of one kind, keyed
    /// by object id (perf line P7): the batch form of
    /// `object_names_map` for wall listings, which used to
    /// pay one primary-key query per card under the store
    /// lock (list_folders, the snapshot seat, the local
    /// showroom list). Ids are chunked so the IN list stays
    /// well under SQLite's bound-parameter limit; objects
    /// with no slots are simply absent from the result,
    /// exactly the empty map the single form returns.
    pub fn object_names_maps(
        &self,
        kind: &str,
        object_ids: &[String],
    ) -> SResult<std::collections::HashMap<String, serde_json::Map<String, serde_json::Value>>>
    {
        let mut out: std::collections::HashMap<
            String,
            serde_json::Map<String, serde_json::Value>,
        > = std::collections::HashMap::new();
        for chunk in object_ids.chunks(400) {
            if chunk.is_empty() {
                continue;
            }
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT object_id, lang, name FROM object_names \
                 WHERE kind=? AND object_id IN ({placeholders}) ORDER BY object_id, lang"
            );
            let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
            let binds: Vec<String> = std::iter::once(kind.to_string())
                .chain(chunk.iter().cloned())
                .collect();
            let rows = stmt
                .query_map(rusqlite::params_from_iter(binds.into_iter()), |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            for (object_id, lang, name) in rows {
                out.entry(object_id)
                    .or_default()
                    .insert(lang, serde_json::Value::String(name));
            }
        }
        Ok(out)
    }

    /// Resolve an object's display name for `lang`:
    /// the requested language's slot, then the first
    /// language's slot, then the base column. Returns None
    /// when the object does not exist.
    pub fn object_name(
        &self,
        kind: &str,
        object_id: &str,
        lang: Option<&str>,
    ) -> SResult<Option<String>> {
        let Some(base) = self.object_base_name(kind, object_id)? else {
            return Ok(None);
        };
        if let Some(want) = lang.filter(|l| !l.is_empty()) {
            if let Some(n) = self.object_name_slot(kind, object_id, want)? {
                return Ok(Some(n));
            }
        }
        let first = self.first_lang_code();
        if let Some(n) = self.object_name_slot(kind, object_id, &first)? {
            return Ok(Some(n));
        }
        Ok(Some(base))
    }

    /// Set an object's name in one language (the effective
    /// language is `lang` when given and non-empty, else the
    /// first language). Only that language's slot is written;
    /// the base column is synced too when the effective
    /// language IS the first language, so every reader that
    /// falls back to the base column sees the rename. (The
    /// unit lead-language co-ownership retired with the old
    /// unit model in retire batch 5.)
    pub fn set_object_name(
        &self,
        kind: &str,
        object_id: &str,
        name: &str,
        lang: Option<&str>,
    ) -> SResult<()> {
        let first = self.first_lang_code();
        let effective: &str = match lang {
            Some(l) if !l.is_empty() => l,
            _ => first.as_str(),
        };
        self.upsert_object_name_slot(kind, object_id, effective, name)?;
        if effective == first.as_str() {
            self.set_object_base_name(kind, object_id, name)?;
        }
        Ok(())
    }
}
