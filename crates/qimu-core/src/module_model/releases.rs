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
            "SELECT major,minor,patch FROM module_index_release_tags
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
                None,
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
        let latest = tx
            .query_row(
                "SELECT t.id,t.commit_id,t.tag,t.major,t.minor,t.patch FROM showroom_releases r
            JOIN module_index_release_tags t ON t.id=r.release_id WHERE r.showroom_id=?1
            ORDER BY t.major DESC,t.minor DESC,t.patch DESC LIMIT 1",
                [&show],
                read_tag,
            )
            .map_err(db)?;
        tx.execute(
            "UPDATE showroom SET canon_index_id=?2,canon_commit_id=?3 WHERE id=?1",
            params![show, latest.id, latest.commit_id],
        )
        .map_err(db)?;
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
