use super::*;

impl Store {
    // ---------- search ----------

    /// Full-text-ish search over extracted slide text and titles; only units
    /// in visible groups are returned (invisible content must not leak).
    pub fn search(
        &self,
        q: &str,
        visible: Option<&HashSet<String>>,
    ) -> SResult<Vec<(UnitRec, VersionRec)>> {
        let escaped = q
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let like = format!("%{escaped}%");
        let mut trashed_units = HashSet::new();
        let mut trashed_vers = HashSet::new();
        {
            let mut trash_stmt = self
                .conn
                .prepare("SELECT kind, object_id FROM trash_items WHERE kind IN ('unit', 'version')")
                .map_err(db_err)?;
            let rows = trash_stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(db_err)?;
            for row in rows {
                let (kind, oid) = row.map_err(db_err)?;
                if kind == "unit" {
                    trashed_units.insert(oid);
                } else {
                    trashed_vers.insert(oid);
                }
            }
        }
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {} FROM versions WHERE status != 'pending' AND (text_all LIKE ?1 ESCAPE '\\' OR pages_json LIKE ?1 ESCAPE '\\') ORDER BY created_ms DESC",
                Self::VERSION_COLS
            ))
            .map_err(db_err)?;
        let versions = stmt
            .query_map(params![like], Self::row_to_version)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let mut out = Vec::new();
        for v in versions {
            if trashed_vers.contains(&v.id) {
                continue;
            }
            let rend = self.get_rendition(&v.rendition_id)?;
            if trashed_units.contains(&rend.unit_id) {
                continue;
            }
            let unit = self.get_unit(&rend.unit_id)?;
            if let Some(set) = visible {
                if !set.contains(&unit.group_id) {
                    continue;
                }
            }
            out.push((unit, v));
            if out.len() >= 100 {
                break;
            }
        }
        Ok(out)
    }
}
