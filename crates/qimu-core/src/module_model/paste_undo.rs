//! A guarded compensating operation for local whole-module paste. Records
//! only the inverse fields the paste actually mutates; the digest is read-only.
use super::*;
use sha2::{Digest, Sha256};

const VERSIONS: &str = "SELECT id FROM module_versions WHERE module_id IN (?1,?2)";
const LANGUAGES: &str = "SELECT id FROM module_language_contents WHERE version_id IN (SELECT id FROM module_versions WHERE module_id IN (?1,?2))";
const PAGES: &str = "SELECT DISTINCT r.page_id FROM module_page_references r JOIN module_page_groups g ON g.id=r.group_id JOIN module_language_contents l ON l.id=g.language_content_id JOIN module_versions v ON v.id=l.version_id WHERE v.module_id IN (?1,?2)";
type Seat = (String, Option<String>, i64);
type Head = (String, String, String);
type Pin = (String, i64, String, String);
type Material = (String, String);

#[derive(Serialize, Deserialize)]
pub(super) struct Inverse {
    source: Module,
    target: String,
    target_folder: String,
    source_versions: Vec<Seat>,
    target_versions: Vec<Seat>,
    source_languages: Vec<(String, String)>,
    heads: Vec<Head>,
    pins: Vec<Pin>,
    materials: Vec<Material>,
    bound: Option<(String, String, bool)>,
}

fn conflict() -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName("模块、页面或引用已变化，不能安全撤销这次合并".into())
}

fn sql_error(error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(error))
}

fn exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [name], |r| r.get(0),
    )
}

fn collect<T, P: rusqlite::Params>(
    conn: &Connection, sql: &str, params: P,
    f: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<Vec<T>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params, f)?;
    rows.collect()
}

impl Inverse {
    pub(super) fn capture(conn: &Connection, source: &str, target: &str) -> rusqlite::Result<Self> {
        let seats = |id: &str| collect(conn, "SELECT v.id,v.number,v.position FROM module_versions v
             WHERE v.module_id=?1 ORDER BY CASE WHEN EXISTS(SELECT 1 FROM module_version_consumptions c
                 WHERE c.version_id=v.id) OR EXISTS(SELECT 1 FROM module_version_trash t WHERE t.version_id=v.id)
                 THEN 0 ELSE 1 END, v.id", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
        let source_languages = collect(conn, "SELECT l.id,l.version_id FROM module_language_contents l
            JOIN module_versions v ON v.id=l.version_id WHERE v.module_id=?1 ORDER BY l.id",
            [source], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let heads = collect(conn, "SELECT DISTINCT b.index_id,b.name,b.head_commit_id
            FROM module_index_branches b JOIN module_index_entries e ON e.commit_id=b.head_commit_id
            WHERE e.module_id=?1 OR e.version_id IN (SELECT id FROM module_versions WHERE module_id=?1)
            ORDER BY b.index_id,b.name", [source], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let pins = collect(conn, "SELECT p.index_id,p.position,p.module_id,p.version_id FROM module_index_pins p
            JOIN module_versions v ON p.version_id=v.id
            WHERE v.module_id=?1 AND NOT EXISTS(SELECT 1 FROM module_index_publish_policy pol
              WHERE pol.index_id=p.index_id AND pol.strategy='frozen')
            ORDER BY p.index_id,p.position", [source], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        let materials = if exists(conn, "product_materials")? {
            collect(conn, "SELECT p.id,p.ref_id FROM product_materials p JOIN module_versions v ON v.id=p.ref_id
                WHERE p.ref_kind='module_version' AND v.module_id=?1 ORDER BY p.id",
                [source], |r| Ok((r.get(0)?, r.get(1)?)))?
        } else { Vec::new() };
        let source_versions = seats(source)?;
        let target_versions = seats(target)?;
        let source = get_module(conn, source)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let target = get_module(conn, target)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        Ok(Self {source, target: target.id, target_folder: target.folder_id, source_versions,
            target_versions, source_languages, heads, pins, materials, bound: None})
    }

    pub(super) fn track_binding(&mut self, conn: &Connection, incoming: &str, dest: &str) -> rusqlite::Result<()> {
        self.bound = Some((incoming.into(), dest.into(), super::paste_module::pasted_formal_identity(conn, dest)?));
        Ok(())
    }

    pub(super) fn save(self, conn: &Connection) -> rusqlite::Result<String> {
        let id = crate::auth::new_id("undo");
        let digest = self.digest(conn)?;
        conn.execute("INSERT INTO module_paste_undo(id,target_id,inverse_json,digest) VALUES(?1,?2,?3,?4)
            ON CONFLICT(target_id) DO UPDATE SET id=excluded.id,inverse_json=excluded.inverse_json,digest=excluded.digest",
            params![id,self.target,serde_json::to_string(&self).map_err(sql_error)?,digest])?;
        Ok(id)
    }

    // A fixed, explicitly scoped set of dependency reads. Undo does not
    // rewrite any of these rows merely because they participate in the hash.
    fn digest(&self, conn: &Connection) -> rusqlite::Result<String> {
        let mut hash = Sha256::new();
        let ids = params![self.source.id, self.target];
        let rel = [
            "SELECT * FROM modules WHERE id IN (?1,?2) ORDER BY id".into(),
            "SELECT * FROM module_versions WHERE module_id IN (?1,?2) ORDER BY id".into(),
            "SELECT * FROM module_trash WHERE module_id IN (?1,?2) ORDER BY module_id".into(),
            format!("SELECT * FROM module_version_trash WHERE version_id IN ({VERSIONS}) ORDER BY version_id"),
            format!("SELECT * FROM module_version_consumptions WHERE version_id IN ({VERSIONS}) OR survivor_version_id IN ({VERSIONS}) ORDER BY version_id"),
            format!("SELECT * FROM module_pasted_formals WHERE version_id IN ({VERSIONS}) ORDER BY version_id"),
            format!("SELECT * FROM module_language_contents WHERE id IN ({LANGUAGES}) ORDER BY id"),
            format!("SELECT * FROM module_page_groups WHERE language_content_id IN ({LANGUAGES}) ORDER BY id"),
            format!("SELECT r.* FROM module_page_references r JOIN module_page_groups g ON g.id=r.group_id WHERE g.language_content_id IN ({LANGUAGES}) ORDER BY r.id"),
            format!("SELECT * FROM module_pages WHERE id IN ({PAGES}) ORDER BY id"),
            format!("SELECT * FROM module_page_contents WHERE page_id IN ({PAGES}) ORDER BY page_id"),
            format!("SELECT * FROM module_page_revisions WHERE page_id IN ({PAGES}) ORDER BY id"),
            format!("SELECT * FROM module_page_translation_links WHERE source_page_id IN ({PAGES}) OR target_page_id IN ({PAGES}) ORDER BY id"),
            format!("SELECT b.* FROM module_index_branches b WHERE EXISTS(SELECT 1 FROM module_index_entries e WHERE e.commit_id=b.head_commit_id AND (e.module_id IN (?1,?2) OR e.version_id IN ({VERSIONS}))) ORDER BY b.index_id,b.name"),
            format!("SELECT p.*,pol.strategy,pol.updated_ms FROM module_index_pins p LEFT JOIN module_index_publish_policy pol ON pol.index_id=p.index_id WHERE p.module_id IN (?1,?2) OR p.version_id IN ({VERSIONS}) ORDER BY p.index_id,p.position"),
        ];
        for query in &rel { digest_query(conn, &mut hash, query, ids)?; }
        // Include publishing surfaces anchored to the affected indexes, not
        // just live branch heads. A publication may point to an earlier commit.
        let indexes = format!("SELECT e_index.index_id FROM module_index_commits e_index
             JOIN module_index_entries e ON e.commit_id=e_index.id WHERE e.module_id IN (?1,?2)
             OR e.version_id IN ({VERSIONS}) UNION SELECT p.index_id FROM module_index_pins p
             WHERE p.module_id IN (?1,?2) OR p.version_id IN ({VERSIONS})");
        digest_query(conn, &mut hash, &format!("SELECT * FROM module_index_publish_policy WHERE index_id IN ({indexes}) ORDER BY index_id"), ids)?;
        digest_query(conn, &mut hash, &format!("SELECT * FROM module_index_frozen_manifests WHERE index_id IN ({indexes}) ORDER BY index_id"), ids)?;
        digest_query(conn, &mut hash, &format!("SELECT * FROM module_index_frozen_entries WHERE index_id IN ({indexes}) ORDER BY index_id,position"), ids)?;
        digest_query(conn, &mut hash, &format!("SELECT * FROM module_index_frozen_pages WHERE index_id IN ({indexes}) ORDER BY index_id,sequence"), ids)?;
        let showroom = if exists(conn, "showroom")? {
            digest_query(conn, &mut hash, &format!("SELECT * FROM showroom WHERE canon_index_id IN ({indexes}) ORDER BY id"), ids)?;
            format!("SELECT id FROM showroom WHERE canon_index_id IN ({indexes})")
        } else { "SELECT NULL WHERE 0".into() };
        if exists(conn, "product_materials")? {
            digest_query(conn, &mut hash, &format!("SELECT * FROM product_materials
                WHERE (ref_kind='module_version' AND ref_id IN ({VERSIONS}))
                OR (ref_kind='module_index' AND ref_id IN ({indexes}))
                OR (ref_kind='showroom' AND ref_id IN ({showroom})) ORDER BY id"), ids)?;
        }
        if exists(conn, "link_shares")? {
            digest_query(conn, &mut hash, &format!("SELECT * FROM link_shares
                WHERE source_id IN ({VERSIONS}) OR source_id IN ({indexes}) OR source_id IN ({showroom})
                ORDER BY token_hash"), ids)?;
        }
        if exists(conn, "groups_tbl")? {
            digest_query(conn, &mut hash, "SELECT * FROM groups_tbl
                WHERE id=?1 OR id=(SELECT group_id FROM modules WHERE id=?2) ORDER BY id",
                params![self.source.group_id,self.target])?;
        }
        if exists(conn, "folders")? {
            digest_query(conn, &mut hash, "SELECT * FROM folders WHERE id IN (?1,?2) ORDER BY id",
                params![self.source.folder_id, self.target_folder])?;
        }
        digest_query(conn, &mut hash, "SELECT id,seat,folder_id,group_id FROM modules WHERE folder_id IN (?1,?2) ORDER BY id",
            params![self.source.folder_id, self.target_folder])?;
        Ok(format!("{:x}", hash.finalize()))
    }
}

fn digest_query(conn: &Connection, hash: &mut Sha256, sql: &str, params: impl rusqlite::Params) -> rusqlite::Result<()> {
    use rusqlite::types::ValueRef;
    hash.update(sql.as_bytes());
    let mut stmt = conn.prepare(sql)?;
    let columns = stmt.column_count();
    let mut rows = stmt.query(params)?;
    while let Some(row) = rows.next()? {
        hash.update([0xff]);
        for i in 0..columns {
            match row.get_ref(i)? {
                ValueRef::Null => hash.update([0]),
                ValueRef::Integer(v) => {hash.update([1]);hash.update(v.to_le_bytes());}
                ValueRef::Real(v) => {hash.update([2]);hash.update(v.to_le_bytes());}
                ValueRef::Text(v) | ValueRef::Blob(v) => {
                    hash.update([if matches!(row.get_ref(i)?, ValueRef::Text(_)) {3} else {4}]);
                    hash.update((v.len() as u64).to_le_bytes());hash.update(v);
                }
            }
        }
    }
    Ok(())
}

/// Local-only one-shot undo; affected branch heads advance to compensation
/// commits, while original commits, freeze manifests and page bytes remain.
pub fn undo_module_paste(conn: &mut Connection, target: &str, undo_id: &str) -> rusqlite::Result<String> {
    let tx = conn.transaction()?;
    let stored: Option<(String,String)> = tx.query_row(
        "SELECT inverse_json,digest FROM module_paste_undo WHERE target_id=?1 AND id=?2",
        params![target,undo_id], |r| Ok((r.get(0)?,r.get(1)?)),
    ).optional()?;
    let Some((json, digest)) = stored else { return Err(conflict()); };
    let before: Inverse = serde_json::from_str(&json).map_err(sql_error)?;
    if before.target != target || before.digest(&tx)? != digest { return Err(conflict()); }
    let m = &before.source;
    tx.execute("INSERT INTO modules(id,name,description,group_id,folder_id,created_ms,seat,pinned_in_use_version_id)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![m.id,m.name,m.description,m.group_id,m.folder_id,m.created_ms,m.seat,m.pinned_in_use_version_id])?;
    for (id,number,position) in &before.source_versions {
        if tx.execute("UPDATE module_versions SET module_id=?2,number=?3,position=?4 WHERE id=?1 AND module_id=?5",
            params![id,m.id,number,position,target])? != 1 { return Err(conflict()); }
    }
    for (id,_,position) in &before.target_versions {
        tx.execute("UPDATE module_versions SET position=?2 WHERE id=?1", params![id,position])?;
    }
    for (group,version) in &before.source_languages {
        if tx.execute("UPDATE module_language_contents SET version_id=?2 WHERE id=?1", params![group,version])? != 1 {
            return Err(conflict());
        }
    }
    if let Some((incoming,dest,had_marker)) = &before.bound {
        if tx.execute("DELETE FROM module_version_consumptions WHERE version_id=?1 AND survivor_version_id=?2",
            params![incoming,dest])? != 1 { return Err(conflict()); }
        if !had_marker { tx.execute("DELETE FROM module_pasted_formals WHERE version_id=?1",[dest])?; }
    }
    for (index,position,module,version) in &before.pins {
        tx.execute("UPDATE module_index_pins SET module_id=?3,version_id=?4 WHERE index_id=?1 AND position=?2
            AND (module_id<>?3 OR version_id<>?4)", params![index,position,module,version])?;
    }
    for (id,version) in &before.materials {
        tx.execute("UPDATE product_materials SET ref_id=?2 WHERE id=?1 AND ref_kind='module_version' AND ref_id<>?2",params![id,version])?;
    }
    for (index,branch,previous) in &before.heads {
        let head = get_index_branch_head(&tx,index,branch)?.ok_or_else(conflict)?;
        if get_index_commit(&tx,previous)?.is_none() { return Err(conflict()); }
        let new = crate::auth::new_id("ic");
        tx.execute("INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
            VALUES(?1,?2,?3,?4,'system','撤销模块合并',?5)",params![new,index,branch,head,crate::auth::now_ms()])?;
        tx.execute("INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
            SELECT ?1,position,module_id,version_id,language,policy_json,entry_json FROM module_index_entries WHERE commit_id=?2",
            params![new,previous])?;
        tx.execute("UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2",params![index,branch,new])?;
    }
    tx.execute("DELETE FROM module_paste_undo WHERE target_id=?1 AND id=?2",params![target,undo_id])?;
    tx.commit()?;
    Ok(before.source.name)
}
