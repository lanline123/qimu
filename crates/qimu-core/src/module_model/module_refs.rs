use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Clone)]
pub struct ModuleReferences {
    pub indexes: BTreeMap<String, (String, BTreeSet<String>)>,
    pub shows: BTreeMap<String, (String, BTreeSet<String>)>,
    pub missing: BTreeMap<String, String>,
    pub editable: BTreeSet<String>,
    pub restorable: BTreeSet<String>,
}

impl crate::store::Store {
    /// Active heads, published boards and the actual anchors of live shows.
    /// Historical commits count only if a show still presents them.
    pub fn module_references(&self) -> Result<ModuleReferences, String> {
        self.read_module_references().map_err(|e| e.to_string())
    }

    fn read_module_references(&self) -> rusqlite::Result<ModuleReferences> {
        let mut out = ModuleReferences::default();
        let mut stmt = self.conn.prepare(
            "WITH refs(ix,mid,kind,sid,title) AS (
                SELECT b.index_id,e.module_id,0,'','' FROM module_index_branches b
                JOIN module_index_entries e ON e.commit_id=b.head_commit_id
                UNION ALL
                SELECT p.index_id,p.module_id,1,'','' FROM module_index_pins p
                UNION ALL
                SELECT s.canon_index_id,p.module_id,2,s.id,s.title FROM showroom s
                JOIN module_index_pins p ON p.index_id=s.canon_index_id
                UNION ALL
                SELECT s.canon_index_id,e.module_id,2,s.id,s.title FROM showroom s
                JOIN module_index_entries e ON e.commit_id=s.canon_commit_id
                WHERE NOT EXISTS (SELECT 1 FROM module_index_pins p WHERE p.index_id=s.canon_index_id)
                  AND NOT EXISTS (SELECT 1 FROM showroom_releases sr WHERE sr.showroom_id=s.id)
                UNION ALL
                -- Local showroom (kind 3): canon_index_id is a
                -- release id, not an index, so the anchor joins
                -- above never see it. It presents its numerically
                -- greatest linked release; that release's entries
                -- are the reference. The index may be trashed or
                -- purged (index_id NULL) while the show stands --
                -- dual-holder retention -- so neither the index
                -- trash filter nor the frozen-manifest filter
                -- (a pin-board concept the local show bypasses)
                -- applies to this kind.
                SELECT coalesce(t.index_id,s.id),e.module_id,3,s.id,s.title FROM showroom s
                JOIN showroom_releases sr ON sr.showroom_id=s.id
                JOIN module_index_release_tags t ON t.id=sr.release_id
                JOIN module_index_entries e ON e.commit_id=t.commit_id
                WHERE NOT EXISTS (
                    SELECT 1 FROM showroom_releases sr2
                    JOIN module_index_release_tags t2 ON t2.id=sr2.release_id
                    WHERE sr2.showroom_id=s.id
                      AND (t2.major,t2.minor,t2.patch) > (t.major,t.minor,t.patch))
             )
             SELECT DISTINCT coalesce(i.id,r.ix),coalesce(i.name,''),r.mid,r.kind,r.sid,r.title,
                    m.id IS NULL OR t.module_id IS NOT NULL OR NOT EXISTS(
                      SELECT 1 FROM module_versions v WHERE v.module_id=r.mid AND v.kind='formal'
                      AND NOT EXISTS(SELECT 1 FROM module_version_trash x WHERE x.version_id=v.id)
                      AND NOT EXISTS(SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id)),
                    coalesce(m.name,n.name,r.mid),t.module_id IS NOT NULL
             FROM refs r LEFT JOIN module_indexes i ON i.id=r.ix
             LEFT JOIN modules m ON m.id=r.mid
             LEFT JOIN module_trash t ON t.module_id=r.mid
             LEFT JOIN purged_module_names n ON n.module_id=r.mid
             WHERE (r.kind=3 OR NOT EXISTS (SELECT 1 FROM module_index_trash x WHERE x.index_id=i.id))
               AND (r.kind IN (0,3) OR NOT EXISTS (
                    SELECT 1 FROM module_index_publish_policy p
                    JOIN module_index_frozen_manifests f ON f.index_id=p.index_id
                    WHERE p.index_id=i.id AND p.strategy='frozen'))
               AND (r.kind NOT IN (2,3) OR NOT EXISTS (
                    SELECT 1 FROM trash_items x WHERE x.kind='showroom' AND x.object_id=r.sid))"
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mid: String = row.get(2)?;
            let kind: i32 = row.get(3)?;
            if row.get::<_, bool>(6)? {
                out.missing.insert(mid.clone(), row.get(7)?);
            }
            if row.get::<_, bool>(8)? {
                out.restorable.insert(mid.clone());
            }
            if kind == 0 {
                out.editable.insert(mid.clone());
            }
            if kind == 2 || kind == 3 {
                out.shows.entry(row.get(4)?).or_insert((row.get(5)?, BTreeSet::new())).1.insert(mid.clone());
            }
            // A local show's release entries are the show's
            // reference, not the index head's; the index side
            // is already counted through its own heads/pins.
            if kind != 3 {
                out.indexes.entry(row.get(0)?).or_insert((row.get(1)?, BTreeSet::new())).1.insert(mid);
            }
        }
        Ok(out)
    }

    /// Keep stored entries intact. Never turn an I/O or resolution error into a skipped slide.
    pub fn playable_entries(&self, entries: Vec<ModuleIndexEntry>)
        -> Result<(Vec<ModuleIndexEntry>, Vec<String>), String>
    {
        let mut kept = Vec::with_capacity(entries.len());
        let mut missing = BTreeMap::new();
        for entry in entries {
            if get_resolved_version(&self.conn, &entry.version_id).map_err(|e| e.to_string())?.is_some() {
                kept.push(entry);
                continue;
            }
            let payload = serde_json::from_str::<serde_json::Value>(&entry.entry_json)
                .map_err(|e| e.to_string())?;
            let id = payload["module_id"].as_str().filter(|s| !s.is_empty())
                .unwrap_or(&entry.version_id);
            let name: Option<String> = self.conn.query_row(
                "SELECT name FROM modules WHERE id=?1 UNION ALL
                 SELECT name FROM purged_module_names WHERE module_id=?1 LIMIT 1",
                [id], |r| r.get(0),
            ).optional().map_err(|e| e.to_string())?;
            missing.insert(id.to_owned(), name.unwrap_or_else(|| id.to_owned()));
        }
        Ok((kept, missing.into_values().collect()))
    }

    pub fn playable_index_entries(&self, index: &str, pins: bool, entries: Vec<ModuleIndexEntry>)
        -> Result<(Vec<ModuleIndexEntry>, Vec<String>), String>
    {
        if pins && self.get_module_index_publish_strategy(index)? == PublishStrategy::Frozen
            && self.read_module_index_frozen_manifest(index)?.is_some()
        {
            return Ok((entries, Vec::new()));
        }
        self.playable_entries(entries)
    }

    /// Rewrite working branches as new commits, preserving entry identities.
    /// A conflicting slot or missing translation rolls back the entire operation.
    pub fn replace_module_and_trash(&mut self, source: &str, target: &str, author: &str) -> Result<(), String> {
        if source == target { return Err("不能用同一个模块替换".into()); }
        let order = self.base_lang_order();
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let apply = || -> rusqlite::Result<()> {
            let version = latest_active_formal_version(&tx, target)?
                .ok_or_else(|| rusqlite::Error::InvalidParameterName("替换模块没有可用正式版".into()))?;
            let mut stmt = tx.prepare(
                "SELECT b.index_id,b.name,b.head_commit_id FROM module_index_branches b
                 WHERE EXISTS (SELECT 1 FROM module_index_entries e
                    WHERE e.commit_id=b.head_commit_id AND e.module_id=?1)
                 AND NOT EXISTS (SELECT 1 FROM module_index_trash t WHERE t.index_id=b.index_id)"
            )?;
            let heads = stmt.query_map([source], |r| Ok((
                r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?
            )))?.collect::<Result<Vec<_>, _>>()?;
            drop(stmt);
            if heads.is_empty() {
                return Err(rusqlite::Error::InvalidParameterName("没有可替换的工作分支，请刷新".into()));
            }
            for (index, branch, head) in heads {
                let mut entries = read_index_entries(&tx, &head)?;
                for entry in &mut entries {
                    let mut payload: serde_json::Value = serde_json::from_str(&entry.entry_json)
                        .map_err(|e| rusqlite::Error::InvalidParameterName(e.to_string()))?;
                    if payload["module_id"].as_str() == Some(source) {
                        entry.version_id = version.id.clone();
                        // The entry-local page order addresses
                        // slots of the SOURCE module's group;
                        // carried onto the replacement module it
                        // would silently reorder different
                        // slides whenever the page counts happen
                        // to match. The replacement starts in
                        // its native order.
                        if let Some(object) = payload.as_object_mut() {
                            // single_page names a page of the
                            // SOURCE module; carried onto the
                            // replacement it could never stand.
                            // The replacement restores the
                            // whole group (M2); a resulting
                            // duplicate slot rejects the whole
                            // commit at commit validation.
                            let removed_order = object.remove("page_order").is_some();
                            let removed_single = object.remove("single_page").is_some();
                            if removed_order || removed_single {
                                entry.entry_json = payload.to_string();
                            }
                        }
                    }
                }
                let next = commit_index_entries_tx(&tx, &index, &branch, author, "替换模块引用", &entries)?;
                // Only advance a locally owned, latest-mode release that
                // exactly matches this head. Never publish unrelated drafts.
                if index_publish_strategy_tier(&tx, &index)? != PublishStrategyTier::Latest {
                    continue;
                }
                let foreign: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM showroom WHERE canon_index_id=?1 AND submitted_by<>?2)",
                    params![index, author], |r| r.get(0),
                )?;
                if foreign { continue; }
                if let Some(board) = list_index_pins(&tx, &index)? {
                    if board.commit_id != head { continue; }
                    set_index_pins_tx(&tx, &index, &next, &order)?;
                }
                tx.execute(
                    "UPDATE showroom SET canon_commit_id=?1
                     WHERE canon_index_id=?2 AND canon_commit_id=?3 AND submitted_by=?4
                     AND NOT EXISTS (SELECT 1 FROM trash_items t WHERE t.kind='showroom' AND t.object_id=showroom.id)",
                    params![next, index, head, author],
                )?;
            }
            trash::delete_module_in_tx(&tx, source)
        };
        apply().map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }
}
