//! One release owns one immutable arrangement. The index and local showroom
//! hold it independently, including while either owner is in the recycle bin.
use super::*;
use crate::store::Store;

#[derive(Debug, Clone, Serialize)]
pub struct ReleaseTag {
    pub id: String,
    pub commit_id: String,
    pub tag: String,
    pub number: SemVer,
}

fn read_tag(r: &rusqlite::Row<'_>) -> rusqlite::Result<ReleaseTag> {
    Ok(ReleaseTag {
        id: r.get(0)?,
        commit_id: r.get(1)?,
        tag: r.get(2)?,
        number: SemVer::new(r.get(3)?, r.get(4)?, r.get(5)?),
    })
}

fn db(e: rusqlite::Error) -> String {
    e.to_string()
}

fn next_number(conn: &Connection, index: &str, branch: &str) -> rusqlite::Result<SemVer> {
    let latest = conn
        .query_row(
            "SELECT major,minor,patch FROM release_numbers
         WHERE index_id=?1 AND branch=?2 ORDER BY major DESC,minor DESC,patch DESC LIMIT 1",
            params![index, branch],
            |r| Ok(SemVer::new(r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(latest.map_or(SemVer::new(1, 0, 0), |n| n.bumped(Increment::Patch)))
}

pub(super) fn add_tag(
    conn: &Connection,
    index: &str,
    branch: &str,
    commit: &str,
    label: Option<&str>,
) -> rusqlite::Result<ReleaseTag> {
    let mut number = match label.and_then(SemVer::parse_lenient) {
        Some(n)
            if n.major <= i64::MAX as u64
                && n.minor <= i64::MAX as u64
                && n.patch <= i64::MAX as u64 =>
        {
            n
        }
        _ => next_number(conn, index, branch)?,
    };
    // Labels are arbitrary strings (including both "v1" and
    // "1.0"); a non-semver label still occupies a numeric
    // slot (the next number at its birth). A later semver
    // label naming that slot must not die on the numeric
    // UNIQUE: preserve the spelling and bump the numeric
    // slot past the collision, the migration path's
    // fallback generalised to live tagging. Bumping from
    // the named number (not jumping to max+1) keeps an old
    // version's ordering old.
    while conn
        .prepare(
            "SELECT 1 FROM module_index_release_tags WHERE index_id=?1
        AND branch=?2 AND major=?3 AND minor=?4 AND patch=?5",
        )?
        .exists(params![
            index,
            branch,
            number.major,
            number.minor,
            number.patch
        ])?
    {
        number = number.bumped(Increment::Patch);
    }
    let tag = match label {
        Some(s) => s.to_owned(),
        None => loop {
            let s = format!("v{}.{}.{}", number.major, number.minor, number.patch);
            if !conn.prepare("SELECT 1 FROM module_index_release_tags WHERE index_id=?1 AND branch=?2 AND tag=?3")?
                .exists(params![index,branch,s])? {break s}
            number = number.bumped(Increment::Patch);
        },
    };
    conn.execute(
        "INSERT INTO release_numbers VALUES(?1,?2,?3,?4,?5)",
        params![index, branch, number.major, number.minor, number.patch],
    )?;
    let id = crate::auth::new_id("release");
    conn.execute(
        "INSERT INTO module_index_release_tags(id,index_id,branch,commit_id,tag,major,minor,patch)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            id,
            index,
            branch,
            commit,
            tag,
            number.major,
            number.minor,
            number.patch
        ],
    )?;
    Ok(ReleaseTag {
        id,
        commit_id: commit.to_owned(),
        tag,
        number,
    })
}

pub(super) fn migrate_tags(conn: &Connection) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(
        "SELECT t.index_id,c.branch,t.commit_id,t.tag
        FROM previous_release_tags t JOIN module_index_commits c ON c.id=t.commit_id
        AND c.index_id=t.index_id ORDER BY c.created_ms,c.id",
    )?;
    let mut rows = stmt.query([])?;
    let mut count = 0i64;
    while let Some(r) = rows.next()? {
        add_tag(
            conn,
            r.get_ref(0)?.as_str()?,
            r.get_ref(1)?.as_str()?,
            r.get_ref(2)?.as_str()?,
            Some(r.get_ref(3)?.as_str()?),
        )?;
        count += 1;
    }
    if count
        != conn.query_row("SELECT COUNT(*) FROM previous_release_tags", [], |r| {
            r.get::<_, i64>(0)
        })?
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(())
}

impl Store {
    /// Tag an explicit history commit or the current head. Never publish
    /// pending page revisions, change the pin board or create a showroom row.
    pub fn tag_index_commit(
        &mut self,
        index: &str,
        branch: Option<&str>,
        commit: Option<&str>,
        label: Option<&str>,
    ) -> Result<ReleaseTag, String> {
        let tx = self.conn.transaction().map_err(db)?;
        ensure_index_active(&tx, index).map_err(db)?;
        let (branch, commit) = match (branch, commit) {
            (Some(branch), None) => (
                branch.to_string(),
                get_index_branch_head(&tx, index, branch)
                    .map_err(db)?
                    .ok_or("当前分支没有已保存的提交")?,
            ),
            (None, Some(id)) => {
                let c = get_index_commit(&tx, id)
                    .map_err(db)?
                    .filter(|c| c.index_id == index)
                    .ok_or("提交不属于当前索引")?;
                (c.branch, c.id)
            }
            _ => return Err("请选择分支或历史提交".into()),
        };
        let label = label.map(str::trim);
        if label.is_some_and(|s| {
            s.is_empty() || s.chars().count() > 32 || s.chars().any(char::is_control)
        }) {
            return Err("标签须为 1 至 32 个字符，不能包含控制字符".into());
        }
        if let Some(existing) = tx
            .query_row(
                "SELECT tag FROM module_index_release_tags WHERE commit_id=?1 AND branch=?2",
                params![commit, branch],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(db)?
        {
            return Err(format!("当前提交已有 Tag {existing}"));
        }
        let tag = add_tag(&tx, index, &branch, &commit, label).map_err(|e| match e {
            rusqlite::Error::SqliteFailure(ref err, _) if err.extended_code == 2067 => {
                "标签名或版本号已使用".to_string()
            }
            _ => db(e),
        })?;
        tx.commit().map_err(db)?;
        Ok(tag)
    }

    pub fn showroom_release_history(&self, showroom: &str) -> Result<Vec<ReleaseTag>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT t.id,t.commit_id,t.tag,t.major,t.minor,t.patch
            FROM showroom_releases r JOIN module_index_release_tags t ON t.id=r.release_id
            WHERE r.showroom_id=?1 ORDER BY t.major DESC,t.minor DESC,t.patch DESC",
            )
            .map_err(db)?;
        let tags = stmt
            .query_map([showroom], read_tag)
            .map_err(db)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db)?;
        Ok(tags)
    }

    pub fn rename_release_tag(&self, id: &str, label: &str) -> Result<(), String> {
        let label = label.trim();
        if label.is_empty() || label.chars().count() > 32 || label.chars().any(char::is_control) {
            return Err("标签须为 1 至 32 个字符，不能包含控制字符".into());
        }
        let (index_id, branch): (Option<String>, String) = self.conn.query_row(
            "SELECT index_id,branch FROM module_index_release_tags WHERE id=?1",
            [id], |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional().map_err(db)?.ok_or("标签不存在或名称已使用")?;
        // A semver-shaped new name moves the numeric slot
        // with it; a free-form name keeps the standing slot
        // (ordering survives the rename). Either collision
        // is a friendly refusal, never a raw UNIQUE error.
        let number = SemVer::parse_lenient(label).filter(|n| {
            n.major <= i64::MAX as u64 && n.minor <= i64::MAX as u64 && n.patch <= i64::MAX as u64
        });
        if let Some(index_id) = &index_id {
            let name_taken: bool = self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM module_index_release_tags
                 WHERE index_id=?1 AND branch=?2 AND tag=?3 AND id<>?4)",
                params![index_id, branch, label, id], |r| r.get(0),
            ).map_err(db)?;
            if name_taken {
                return Err("标签名已使用，请换一个标签".into());
            }
            if let Some(n) = number {
                let number_taken: bool = self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM module_index_release_tags
                     WHERE index_id=?1 AND branch=?2 AND major=?3 AND minor=?4 AND patch=?5 AND id<>?6)",
                    params![index_id, branch, n.major, n.minor, n.patch, id], |r| r.get(0),
                ).map_err(db)?;
                if number_taken {
                    return Err("版本号已使用，请换一个标签".into());
                }
            }
        }
        let changed = match number {
            Some(n) => self.conn.execute(
                "UPDATE module_index_release_tags SET tag=?2,major=?3,minor=?4,patch=?5 WHERE id=?1
                AND NOT EXISTS(SELECT 1 FROM showroom_releases a JOIN showroom_releases b
                  ON a.showroom_id=b.showroom_id JOIN module_index_release_tags other ON other.id=b.release_id
                  WHERE a.release_id=?1 AND b.release_id<>?1 AND other.tag=?2)",
                params![id, label, n.major, n.minor, n.patch]),
            None => self.conn.execute(
                "UPDATE module_index_release_tags SET tag=?2 WHERE id=?1
                AND NOT EXISTS(SELECT 1 FROM showroom_releases a JOIN showroom_releases b
                  ON a.showroom_id=b.showroom_id JOIN module_index_release_tags other ON other.id=b.release_id
                  WHERE a.release_id=?1 AND b.release_id<>?1 AND other.tag=?2)",
                params![id, label]),
        }.map_err(|e| match e {
            rusqlite::Error::SqliteFailure(ref err, _) if err.extended_code == 2067 => {
                "标签名或版本号已使用，请换一个标签".to_string()
            }
            _ => db(e),
        })?;
        if changed == 0 {
            return Err("标签不存在或名称已使用".into());
        }
        Ok(())
    }

    // Local showroom anchors use a release ID instead of a mutable index
    // head. This keeps a later pin-board publication out of earlier shows.
    pub fn publish_local_release(
        &mut self,
        index_id: &str,
        branch: &str,
        commit_id: &str,
        owner: &str,
    ) -> Result<String, String> {
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        let index = self
            .get_module_index(index_id)?
            .ok_or("索引不存在或已删除")?;
        let commit = self
            .get_module_index_commit(commit_id)?
            .filter(|c| c.index_id == index_id)
            .ok_or("提交不属于当前索引")?;
        if commit.branch != branch
            && self
                .get_module_index_branch_head(index_id, branch)?
                .as_deref()
                != Some(commit_id)
        {
            return Err("提交不属于当前分支".into());
        }
        let entries = self.read_module_index_entries_resolved(commit_id)?;
        // A missing module refuses the whole publication by
        // name, like submission packaging: silently freezing
        // the surviving entries would present a partial deck
        // as the published release.
        let (playable, missing) = self.playable_entries(entries)?;
        if !missing.is_empty() {
            return Err(format!(
                "存在缺失模块，不能发布到演示：{}。请先修复缺失模块",
                missing.join("、")
            ));
        }
        if playable.is_empty() {
            return Err("没有可发布的模块".into());
        }
        let existing = tx
            .query_row(
                "SELECT id,commit_id,tag,major,minor,patch FROM module_index_release_tags
            WHERE index_id=?1 AND branch=?2 AND commit_id=?3",
                params![index_id, branch, commit_id],
                read_tag,
            )
            .optional()
            .map_err(db)?;
        let release = match existing {
            Some(t) => t,
            None => add_tag(&tx, index_id, branch, commit_id, None).map_err(db)?,
        };
        // Self-heal dangling links first: a showroom row
        // deleted out from under its release links used to
        // be picked as `prior` forever, and every later
        // publish died on "restore it from the recycle bin"
        // for a presentation that no longer exists anywhere.
        tx.execute(
            "DELETE FROM showroom_releases
             WHERE release_id IN (SELECT id FROM module_index_release_tags
                                  WHERE index_id=?1 AND branch=?2)
               AND showroom_id NOT IN (SELECT id FROM showroom)",
            params![index_id, branch],
        )
        .map_err(db)?;
        // The standing local show for this branch is this
        // owner's live one; another owner's show, or a
        // non-live (pending/rejected) row that happens to
        // link the same releases, is never adopted.
        // Deterministic pick when history left several.
        let prior: Option<String> = tx
            .query_row(
                "SELECT r.showroom_id FROM showroom_releases r
            JOIN module_index_release_tags t ON t.id=r.release_id
            JOIN showroom s ON s.id=r.showroom_id
            WHERE t.index_id=?1 AND t.branch=?2
              AND s.submitted_by=?3 AND s.state='live'
            ORDER BY s.created_ms,s.id LIMIT 1",
                params![index_id, branch, owner],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        let show = if let Some(id) = prior {
            if self.get_showroom(&id)?.is_none() {
                return Err("请先从回收站恢复该演示".into());
            }
            id
        } else {
            let title = if branch == "main" {
                index.name
            } else {
                format!("{} · {}", index.name, branch)
            };
            self.insert_showroom_canonical(
                &title,
                "",
                &release.id,
                commit_id,
                owner,
                "live",
                self.inherited_showroom_folder(&index.folder_id)?.as_deref(),
                crate::store::SCOPE_ORG_PUBLIC,
            )?
            .id
        };
        tx.execute(
            "INSERT INTO showroom_releases(showroom_id,release_id) VALUES(?1,?2)
            ON CONFLICT DO NOTHING",
            params![show, release.id],
        )
        .map_err(db)?;
        self.sync_release_anchor(&show)?;
        tx.commit().map_err(db)?;
        Ok(show)
    }

    /// The tag a branch holds on one commit, if any — the
    /// publish receipt names it beside the presenting tag.
    pub fn release_tag_for(
        &self,
        index_id: &str,
        branch: &str,
        commit_id: &str,
    ) -> Result<Option<ReleaseTag>, String> {
        self.conn
            .query_row(
                "SELECT id,commit_id,tag,major,minor,patch FROM module_index_release_tags
                 WHERE index_id=?1 AND branch=?2 AND commit_id=?3",
                params![index_id, branch, commit_id],
                read_tag,
            )
            .optional()
            .map_err(db)
    }

    pub fn has_local_release(&self, id: &str) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM showroom_releases WHERE release_id=?1)",
                [id],
                |row| row.get(0),
            )
            .map_err(db)
    }

    pub fn local_release_title(
        &self,
        anchor: &str,
        commit: Option<&str>,
    ) -> Result<Option<String>, String> {
        if !anchor.starts_with("release_") {
            return Ok(None);
        }
        self.conn
            .query_row(
                "SELECT s.title FROM module_index_release_tags t
            JOIN showroom_releases r ON r.release_id=t.id JOIN showroom s ON s.id=r.showroom_id
            WHERE t.id=?1 AND t.commit_id=?2",
                params![anchor, commit],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)
    }
}
impl Store {
    pub fn local_release_labels(
        &self,
    ) -> Result<std::collections::HashMap<String, (String, String)>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT t.id,printf('v%d.%d.%d',major,minor,patch),tag
            FROM showroom s JOIN module_index_release_tags t ON s.canon_index_id=t.id",
            )
            .map_err(db)?;
        let map = stmt
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)?;
        Ok(map)
    }

    pub fn get_showroom_release(
        &self,
        show: &str,
        release: &str,
    ) -> Result<Option<crate::store::ShowroomRec>, String> {
        if show.contains('@') || !release.starts_with("release_") {
            return Ok(None);
        }
        let Some(mut item) = self.get_showroom(show)? else {
            return Ok(None);
        };
        let Some(commit) = self
            .conn
            .query_row(
                "SELECT t.commit_id FROM module_index_release_tags t
            JOIN showroom_releases r ON r.release_id=t.id WHERE r.showroom_id=?1 AND t.id=?2",
                params![show, release],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(db)?
        else {
            return Ok(None);
        };
        item.id = format!("{show}@{release}");
        item.canon_index_id = Some(release.into());
        item.canon_commit_id = Some(commit);
        Ok(Some(item))
    }

    pub fn showroom_default_release(&self, show: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT default_release FROM release_preferences WHERE showroom_id=?1",
                [show],
                |r| r.get(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(db)
    }

    fn sync_release_anchor(&self, show: &str) -> Result<(), String> {
        let preferred = self.showroom_default_release(show)?;
        let (id, commit): (String, String) = self
            .conn
            .query_row(
                "SELECT t.id,t.commit_id FROM showroom_releases r
            JOIN module_index_release_tags t ON r.release_id=t.id WHERE r.showroom_id=?1
            ORDER BY (t.id=?2) DESC,t.major DESC,t.minor DESC,t.patch DESC LIMIT 1",
                params![show, preferred],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(db)?;
        self.conn
            .execute(
                "UPDATE showroom SET canon_index_id=?2,canon_commit_id=?3 WHERE id=?1",
                params![show, id, commit],
            )
            .map_err(db)?;
        Ok(())
    }

    pub fn set_showroom_default_release(&self, show: &str, id: Option<&str>) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        if let Some(id) = id {
            self.get_showroom_release(show, id)?
                .ok_or("演示版本不存在")?;
        }
        tx.execute(
            "INSERT INTO release_preferences(showroom_id,default_release) VALUES(?1,?2)
            ON CONFLICT(showroom_id) DO UPDATE SET default_release=excluded.default_release",
            params![show, id],
        )
        .map_err(db)?;
        self.sync_release_anchor(show)?;
        tx.commit().map_err(db)
    }

    pub fn remove_showroom_release(&self, show: &str, id: &str) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        let item = self
            .get_showroom_release(show, id)?
            .ok_or("演示版本不存在")?;
        if self.showroom_release_history(show)?.len() == 1 {
            self.trash_add("showroom", show, &item.title, "演示厅", &item.submitted_by)?;
        } else {
            tx.execute(
                "DELETE FROM showroom_releases WHERE showroom_id=?1 AND release_id=?2",
                params![show, id],
            )
            .map_err(db)?;
            tx.execute("UPDATE release_preferences SET default_release=NULL WHERE showroom_id=?1 AND default_release=?2",
                params![show,id]).map_err(db)?;
            self.sync_release_anchor(show)?;
            self.collect_detached_release(id)?;
        }
        tx.commit().map_err(db)
    }

    pub(crate) fn collect_detached_release(&self, id: &str) -> Result<(), String> {
        let removed:Option<String>=self.conn.query_row("DELETE FROM module_index_release_tags WHERE id=?1
            AND index_id IS NULL AND NOT EXISTS (SELECT 1 FROM showroom_releases WHERE release_id=?1)
            RETURNING commit_id",[id],|r|r.get(0)).optional().map_err(db)?;
        if let Some(commit) = removed {
            self.conn.execute("DELETE FROM module_index_commits WHERE id=?1
                AND NOT EXISTS(SELECT 1 FROM module_indexes i WHERE i.id=module_index_commits.index_id)
                AND NOT EXISTS(SELECT 1 FROM module_index_release_tags WHERE commit_id=?1)",[commit]).map_err(db)?;
        }
        Ok(())
    }

    pub fn release_source_index(&self, id: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT index_id FROM module_index_release_tags WHERE id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(db)
    }

    pub fn detach_index_tag(&self, index: &str, commit: &str) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        ensure_index_active(&tx, index).map_err(db)?;
        let id:String=tx.query_row("UPDATE module_index_release_tags SET index_id=NULL
            WHERE index_id=?1 AND commit_id=?2 AND branch=(SELECT branch FROM module_index_commits WHERE id=?2)
            RETURNING id",params![index,commit],|r|r.get(0)).map_err(db)?;
        self.collect_detached_release(&id)?;
        tx.commit().map_err(db)
    }

    pub fn reset_showroom_title(&self, show: &str) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        let title:String=tx.query_row("SELECT i.name || CASE WHEN t.branch='main' THEN '' ELSE ' · '||t.branch END
            FROM showroom s JOIN module_index_release_tags t ON s.canon_index_id=t.id JOIN module_indexes i ON i.id=t.index_id
            WHERE s.id=?1",[show],|r|r.get(0)).optional().map_err(db)?.ok_or("来源索引不存在")?;
        tx.execute(
            "UPDATE showroom SET title=?2 WHERE id=?1",
            params![show, title],
        )
        .map_err(db)?;
        tx.execute(
            "UPDATE release_preferences SET custom_title=0 WHERE showroom_id=?1",
            [show],
        )
        .map_err(db)?;
        tx.commit().map_err(db)
    }

    fn inherited_showroom_folder(&self, folder: &str) -> Result<Option<String>, String> {
        if folder.is_empty() {
            return Ok(None);
        }
        let all = self.list_folders()?;
        let mut path = Vec::new();
        let mut current = folder;
        while let Some(f) = all.iter().find(|f| f.id == current) {
            if path.len() >= all.len() {
                return Err("文件夹层级异常".into());
            }
            path.push(f.name.as_str());
            current = f.parent_id.as_deref().unwrap_or("");
        }
        let mut parent = None;
        for name in path.into_iter().rev() {
            parent = Some(
                match all
                    .iter()
                    .find(|f| f.scope == "showroom" && f.parent_id == parent && f.name == name)
                {
                    Some(f) => f.id.clone(),
                    None => {
                        self.create_folder(name, parent.as_deref(), "showroom", None)?
                            .id
                    }
                },
            );
        }
        Ok(parent)
    }

    pub fn index_from_release(
        &self,
        show: &str,
        release: &str,
        independent: bool,
        group: &str,
        owner: &str,
    ) -> Result<String, String> {
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        let item = self
            .get_showroom_release(show, release)?
            .ok_or("演示版本不存在")?;
        if !independent {
            if let Some(id) = self.release_source_index(release)? {
                if is_index_trashed(&tx, &id).map_err(db)? {
                    restore_index(&tx, &id).map_err(db)?;
                }
                tx.commit().map_err(db)?;
                return Ok(id);
            }
        }
        let id = crate::auth::new_id("idx");
        let now = crate::auth::now_ms();
        let head = crate::auth::new_id("ic");
        let source = item.canon_commit_id.ok_or("历史版本不存在")?;
        tx.execute("INSERT INTO module_indexes(id,name,group_id,folder_id,created_ms) VALUES(?1,?2,?3,'',?4)",
            params![id,item.title,group,now]).map_err(db)?;
        tx.execute("INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms) VALUES(?1,'main',?2,?3)",
            params![id,head,now]).map_err(db)?;
        tx.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,author,message,created_ms)
            VALUES(?1,?2,'main',?3,'从演示创建索引',?4)",
            params![head, id, owner, now],
        )
        .map_err(db)?;
        tx.execute("INSERT INTO module_index_entries SELECT ?1,position,module_id,version_id,language,policy_json,entry_json
            FROM module_index_entries WHERE commit_id=?2",params![head,source]).map_err(db)?;
        if !independent {
            for t in self.showroom_release_history(show)? {
                if self.release_source_index(&t.id)?.is_some() {
                    return Err("此演示仍有关联索引".into());
                }
                let mut commit = t.commit_id;
                let shared:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM module_index_release_tags WHERE commit_id=?1 AND id<>?2)",
                    params![commit,t.id],|r|r.get(0)).map_err(db)?;
                if shared {
                    let copy = crate::auth::new_id("ic");
                    tx.execute("INSERT INTO module_index_commits SELECT ?1,?2,'main',NULL,author,message,created_ms FROM module_index_commits WHERE id=?3",params![copy,id,commit]).map_err(db)?;
                    tx.execute("INSERT INTO module_index_entries SELECT ?1,position,module_id,version_id,language,policy_json,entry_json FROM module_index_entries WHERE commit_id=?2",params![copy,commit]).map_err(db)?;
                    commit = copy;
                } else {
                    tx.execute("UPDATE module_index_commits SET index_id=?1,branch='main',parent_commit_id=NULL WHERE id=?2",params![id,commit]).map_err(db)?;
                }
                tx.execute("UPDATE module_index_release_tags SET index_id=?1,branch='main',commit_id=?3 WHERE id=?2",params![id,t.id,commit]).map_err(db)?;
                tx.execute(
                    "INSERT INTO release_numbers VALUES(?1,'main',?2,?3,?4)",
                    params![id, t.number.major, t.number.minor, t.number.patch],
                )
                .map_err(db)?;
            }
            self.sync_release_anchor(show)?;
        }
        tx.commit().map_err(db)?;
        Ok(id)
    }
}
