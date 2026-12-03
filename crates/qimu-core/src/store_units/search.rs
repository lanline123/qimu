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
        let like = format!("%{q}%");
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {} FROM versions WHERE text_all LIKE ?1 OR pages_json LIKE ?1 ORDER BY created_ms DESC LIMIT 100",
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
            let rend = self.get_rendition(&v.rendition_id)?;
            let unit = self.get_unit(&rend.unit_id)?;
            if let Some(set) = visible {
                if !set.contains(&unit.group_id) {
                    continue;
                }
            }
            out.push((unit, v));
        }
        Ok(out)
    }
}
