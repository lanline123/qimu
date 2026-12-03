use super::*;

impl Store {
    fn row_to_unit(r: &rusqlite::Row) -> rusqlite::Result<UnitRec> {
        Ok(UnitRec {
            id: r.get(0)?,
            name: r.get(1)?,
            folder_id: r.get(2)?,
            group_id: r.get(3)?,
            maintainer: r.get(4)?,
            lead_lang: r.get(5)?,
            description: r.get(6)?,
            current_revision: r.get(7)?,
            created_ms: r.get(8)?,
            sort: r.get(9)?,
        })
    }

    /// Home-scope gate for new entities (sidebar isolation as a
    /// data constraint, not just client discipline — unified
    /// content model, user ruling 2026-11-25): a content unit may
    /// only be created under a content-scope folder, an index
    /// only under an index-scope folder. No folder at all (None
    /// or empty) is the virtual 未分类 home and always legal. A
    /// folder id that does not exist, or whose scope belongs to
    /// another surface's tree, is refused with a plain error
    /// instead of landing as-is. Every creation path funnels
    /// through here: the REST handlers, the client's local
    /// dispatch, import, and internal derivations all call
    /// create_unit / create_index.
    pub(crate) fn check_home_folder(
        &self,
        folder_id: Option<&str>,
        want_scope: &str,
        what: &str,
    ) -> SResult<()> {
        let Some(fid) = folder_id.filter(|f| !f.is_empty()) else {
            return Ok(());
        };
        let folder = self.list_folders()?.into_iter().find(|f| f.id == fid);
        match folder {
            None => Err("目标文件夹不存在".into()),
            Some(f) if f.scope == want_scope => Ok(()),
            Some(f) => {
                let area = match f.scope.as_str() {
                    "showroom" => "演示·公共",
                    "library" => "演示·我的",
                    "inbox" => "演示·分享",
                    "content" => "页面",
                    "index" => "索引",
                    _ => "其他",
                };
                Err(format!(
                    "{what}不能建在这个文件夹下：该文件夹属于「{area}」目录"
                ))
            }
        }
    }

    pub fn create_unit(
        &self,
        name: &str,
        folder_id: Option<&str>,
        group_id: &str,
        maintainer: &str,
        lead_lang: &str,
        description: &str,
    ) -> SResult<UnitRec> {
        self.check_home_folder(folder_id, "content", "内容块")?;
        let id = new_id("unt");
        // New units land at the end of the wall order (the
        // folders' create does the same with its sort column).
        let sort: i64 = self
            .conn
            .query_row("SELECT COALESCE(MAX(sort),0)+1 FROM units", [], |r| {
                r.get(0)
            })
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT INTO units(id, name, folder_id, group_id, maintainer, lead_lang, description, current_revision, created_ms, sort) VALUES(?1,?2,?3,?4,?5,?6,?7,1,?8,?9)",
                params![id, name, folder_id, group_id, maintainer, lead_lang, description, now_ms(), sort],
            )
            .map_err(db_err)?;
        if !lead_lang.is_empty() {
            self.upsert_object_name_slot("unit", &id, lead_lang, name)?;
        }
        self.get_unit(&id)
    }

    pub fn get_unit(&self, id: &str) -> SResult<UnitRec> {
        self.conn
            .query_row(
                "SELECT id, name, folder_id, group_id, maintainer, lead_lang, description, current_revision, created_ms, sort FROM units WHERE id=?1",
                params![id],
                Self::row_to_unit,
            )
            .map_err(db_err)
    }

    pub fn list_units(&self, visible: Option<&HashSet<String>>) -> SResult<Vec<UnitRec>> {
        let all = {
            let mut stmt = self
                .conn
                .prepare("SELECT id, name, folder_id, group_id, maintainer, lead_lang, description, current_revision, created_ms, sort FROM units ORDER BY sort, name")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], Self::row_to_unit)
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        let trashed = self.trashed_ids("unit")?;
        let all: Vec<UnitRec> = all
            .into_iter()
            .filter(|u| !trashed.contains(&u.id))
            .collect();
        Ok(match visible {
            None => all,
            Some(set) => all
                .into_iter()
                .filter(|u| set.contains(&u.group_id))
                .collect(),
        })
    }

    pub fn update_unit(
        &self,
        id: &str,
        name: Option<&str>,
        folder_id: Option<Option<&str>>,
        maintainer: Option<&str>,
        description: Option<&str>,
        name_lang: Option<&str>,
    ) -> SResult<UnitRec> {
        let mut u = self.get_unit(id)?;
        if let Some(n) = name {
            self.set_object_name("unit", id, n, name_lang)?;
            u = self.get_unit(id)?;
        }
        if let Some(f) = folder_id {
            // Moving a unit is a home change like creating one
            // (audit N3): the create-side scope gate must hold
            // here too, or sidebar isolation is creation-time
            // discipline only and the unit lands in another
            // surface's tree (or a dangling folder) and vanishes
            // from every wall.
            self.check_home_folder(f, "content", "内容块")?;
            u.folder_id = f.map(|s| s.to_string());
        }
        if let Some(m) = maintainer {
            u.maintainer = m.into();
        }
        if let Some(d) = description {
            u.description = d.into();
        }
        self.conn
            .execute(
                "UPDATE units SET name=?2, folder_id=?3, maintainer=?4, description=?5 WHERE id=?1",
                params![u.id, u.name, u.folder_id, u.maintainer, u.description],
            )
            .map_err(db_err)?;
        self.get_unit(id)
    }

    pub fn bump_unit_revision(&self, unit_id: &str) -> SResult<i64> {
        self.conn
            .execute(
                "UPDATE units SET current_revision = current_revision + 1 WHERE id=?1",
                params![unit_id],
            )
            .map_err(db_err)?;
        Ok(self.get_unit(unit_id)?.current_revision)
    }

    /// Move one or more units (content-wall card drag-and-drop,
    /// user ruling 2026-11-25): rehome the batch into
    /// `target_folder` (None = the folder-less tail group) and
    /// seat it in front of `before_id` there (None = last). The
    /// batch keeps its current relative order. Persistence is
    /// the folders' caliber, not a new one: the single global
    /// `sort` column is renumbered over the whole library along
    /// folder groups, which is exactly the order `list_units`
    /// returns and the wall renders group by group, so every
    /// folder's relative card order is preserved. The home gate
    /// is `update_unit`'s (`check_home_folder`): the target must
    /// be a content-scope folder, so a drag can never file a
    /// block into another surface's tree. A `before_id` that is
    /// inside the batch or absent from the target group seats
    /// the batch at the group's end.
    pub fn move_units(
        &self,
        ids: &[String],
        target_folder: Option<&str>,
        before_id: Option<&str>,
    ) -> SResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.check_home_folder(target_folder, "content", "内容块")?;
        let all = self.list_units(None)?;
        let folders = self.list_folders()?;
        // Group key of a unit: its folder's id when that folder
        // still exists, "" for the folder-less tail group (the
        // wall renders dangling-folder units in the tail group
        // too, so the two share one order).
        let key_of = |u: &UnitRec| -> String {
            match &u.folder_id {
                Some(fid) if folders.iter().any(|f| &f.id == fid) => fid.clone(),
                _ => String::new(),
            }
        };
        // The batch in current list (display) order.
        let want: HashSet<&String> = ids.iter().collect();
        let mut batch: Vec<String> = Vec::new();
        for u in &all {
            if want.contains(&u.id) && !batch.contains(&u.id) {
                batch.push(u.id.clone());
            }
        }
        if batch.len() != want.len() {
            return Err("要移动的内容块不存在".into());
        }
        let target_key = match target_folder {
            Some(fid) if !fid.is_empty() => fid.to_string(),
            _ => String::new(),
        };
        // Per-folder groups, each in current list order.
        let mut groups: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for u in &all {
            groups.entry(key_of(u)).or_default().push(u.id.clone());
        }
        for list in groups.values_mut() {
            list.retain(|x| !batch.contains(x));
        }
        let list = groups.entry(target_key.clone()).or_default();
        let pos = before_id
            .and_then(|b| list.iter().position(|x| x == b))
            .unwrap_or(list.len());
        for (off, id) in batch.iter().enumerate() {
            list.insert(pos + off, id.clone());
        }
        // Renumber along the groups: folders in folder-list
        // order, the tail group last. Only intra-group order is
        // visible (the wall groups by folder), and this walk
        // preserves every group's relative order.
        let mut order: Vec<String> = Vec::new();
        for f in &folders {
            if let Some(list) = groups.get(&f.id) {
                order.extend(list.iter().cloned());
            }
        }
        if let Some(list) = groups.get("") {
            order.extend(list.iter().cloned());
        }
        for (key, list) in &groups {
            if !key.is_empty() && !folders.iter().any(|f| &f.id == key) {
                order.extend(list.iter().cloned());
            }
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let new_home: Option<&str> = if target_key.is_empty() {
            None
        } else {
            Some(target_key.as_str())
        };
        for id in &batch {
            tx.execute(
                "UPDATE units SET folder_id=?2 WHERE id=?1",
                params![id, new_home],
            )
            .map_err(db_err)?;
        }
        for (idx, uid) in order.iter().enumerate() {
            tx.execute(
                "UPDATE units SET sort=?2 WHERE id=?1",
                params![uid, (idx + 1) as i64],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn get_or_create_rendition(
        &self,
        unit_id: &str,
        form: &str,
        lang: &str,
    ) -> SResult<RenditionRec> {
        let existing = self
            .conn
            .query_row(
                "SELECT id, unit_id, form, lang FROM renditions WHERE unit_id=?1 AND form=?2 AND lang=?3",
                params![unit_id, form, lang],
                |r| {
                    Ok(RenditionRec {
                        id: r.get(0)?,
                        unit_id: r.get(1)?,
                        form: r.get(2)?,
                        lang: r.get(3)?,
                    })
                },
            )
            .ok();
        if let Some(r) = existing {
            return Ok(r);
        }
        let id = new_id("rnd");
        self.conn
            .execute(
                "INSERT INTO renditions(id, unit_id, form, lang) VALUES(?1,?2,?3,?4)",
                params![id, unit_id, form, lang],
            )
            .map_err(db_err)?;
        Ok(RenditionRec {
            id,
            unit_id: unit_id.into(),
            form: form.into(),
            lang: lang.into(),
        })
    }

    pub fn get_rendition(&self, id: &str) -> SResult<RenditionRec> {
        self.conn
            .query_row(
                "SELECT id, unit_id, form, lang FROM renditions WHERE id=?1",
                params![id],
                |r| {
                    Ok(RenditionRec {
                        id: r.get(0)?,
                        unit_id: r.get(1)?,
                        form: r.get(2)?,
                        lang: r.get(3)?,
                    })
                },
            )
            .map_err(db_err)
    }

    /// The birth language of a brand-new version in this
    /// rendition (per-version language model, user ruling
    /// 2026-12-03): the rendition's own lang, which survives
    /// in the new model as exactly this — the container's
    /// birth language a version with no source version is
    /// stamped with. A missing rendition stamps empty; the
    /// `Store::open` backfill and the read-side fallback
    /// heal an empty stamp, never a wrong one.
    pub(super) fn rendition_birth_lang(&self, rendition_id: &str) -> String {
        self.get_rendition(rendition_id)
            .map(|r| r.lang)
            .unwrap_or_default()
    }

    pub fn list_renditions(&self, unit_id: &str) -> SResult<Vec<RenditionRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, unit_id, form, lang FROM renditions WHERE unit_id=?1 ORDER BY form, lang")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![unit_id], |r| {
                Ok(RenditionRec {
                    id: r.get(0)?,
                    unit_id: r.get(1)?,
                    form: r.get(2)?,
                    lang: r.get(3)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }
}
