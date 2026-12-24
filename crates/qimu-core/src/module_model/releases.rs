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

/// add_tag's refusal channel: a database failure, or a
/// named, user-facing refusal (a reattach collision the
/// caller must show verbatim instead of a raw SQLite
/// UNIQUE error).
pub(super) enum AddTagError {
    Db(rusqlite::Error),
    Friendly(String),
}

impl From<rusqlite::Error> for AddTagError {
    fn from(e: rusqlite::Error) -> Self {
        AddTagError::Db(e)
    }
}

impl std::fmt::Display for AddTagError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AddTagError::Db(e) => write!(f, "{e}"),
            AddTagError::Friendly(m) => write!(f, "{m}"),
        }
    }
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
    match latest {
        None => Ok(SemVer::new(1, 0, 0)),
        Some(n) => n.checked_bumped(Increment::Patch).ok_or_else(|| {
            rusqlite::Error::InvalidParameterName("版本号超出范围".into())
        }),
    }
}

pub(super) fn add_tag(
    conn: &Connection,
    index: &str,
    branch: &str,
    commit: &str,
    label: Option<&str>,
) -> Result<ReleaseTag, AddTagError> {
    // A published tag can outlive its index association. Reattach the
    // same release so existing default selections and fixed links survive.
    if let Some(mut retained) = conn
        .query_row(
            "SELECT id,commit_id,tag,major,minor,patch FROM module_index_release_tags
             WHERE index_id IS NULL AND branch=?2 AND commit_id=?3
             AND EXISTS(SELECT 1 FROM module_index_commits WHERE id=?3 AND index_id=?1)",
            params![index, branch, commit],
            read_tag,
        )
        .optional()?
    {
        // A label that differs from the retained name is a
        // rename of an already-published release, not a
        // fresh naming: it must pass the same guard
        // rename_release_tag enforces (no sibling release
        // in a showroom this one is linked into may carry
        // the new name), or reattach becomes a side door
        // that silently renames a published version past
        // that guard. Checked below, before any write.
        let renamed = label.is_some_and(|name| name != retained.tag);
        if let Some(name) = label {
            retained.tag = name.to_owned();
        }
        // While this tag floated detached, the branch may
        // have grown another tag carrying its name or its
        // numeric slot. The UPDATE below would die on the
        // UNIQUE(index_id,branch,tag) / UNIQUE(index_id,
        // branch,major,minor,patch) constraints with a raw
        // SQLite error; refuse by name instead, before any
        // write, so the retained release stays detached
        // and untouched.
        let name_taken: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_index_release_tags
             WHERE index_id=?1 AND branch=?2 AND tag=?3 AND id<>?4)",
            params![index, branch, retained.tag, retained.id],
            |r| r.get(0),
        )?;
        if name_taken {
            return Err(AddTagError::Friendly(format!(
                "Tag「{}」已被占用：该索引分支上已有同名版本，请先重命名或移除占用它的 Tag",
                retained.tag
            )));
        }
        let slot_taken: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_index_release_tags
             WHERE index_id=?1 AND branch=?2 AND major=?3 AND minor=?4 AND patch=?5
               AND id<>?6)",
            params![
                index,
                branch,
                retained.number.major,
                retained.number.minor,
                retained.number.patch,
                retained.id
            ],
            |r| r.get(0),
        )?;
        if slot_taken {
            return Err(AddTagError::Friendly(format!(
                "Tag「{}」的版本号 v{}.{}.{} 已被占用：该索引分支上已有同号版本，请先处理占用它的 Tag",
                retained.tag, retained.number.major, retained.number.minor, retained.number.patch
            )));
        }
        if renamed {
            let show_taken: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM showroom_releases a
                 JOIN showroom_releases b ON a.showroom_id=b.showroom_id
                 JOIN module_index_release_tags other ON other.id=b.release_id
                 WHERE a.release_id=?1 AND b.release_id<>?1 AND other.tag=?2)",
                params![retained.id, retained.tag],
                |r| r.get(0),
            )?;
            if show_taken {
                return Err(AddTagError::Friendly(format!(
                    "演示中已有同名版本「{}」，请先重命名 Tag",
                    retained.tag
                )));
            }
        }
        conn.execute(
            "UPDATE module_index_release_tags SET index_id=?1, tag=?2 WHERE id=?3",
            params![index, retained.tag, retained.id],
        )?;
        // The retained number's release_numbers row may
        // have died with a purged index (FK cascade) while
        // the tag floated; backfill it so next_number and
        // the numeric-slot guard keep seeing the slot as
        // occupied. INSERT OR IGNORE: a surviving row is
        // already the same fact.
        conn.execute(
            "INSERT OR IGNORE INTO release_numbers VALUES(?1,?2,?3,?4,?5)",
            params![
                index,
                branch,
                retained.number.major,
                retained.number.minor,
                retained.number.patch
            ],
        )?;
        return Ok(retained);
    }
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
            "SELECT 1 FROM release_numbers WHERE index_id=?1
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
        number = number.checked_bumped(Increment::Patch).ok_or_else(|| {
            AddTagError::Friendly("版本号超出范围".into())
        })?;
    }
    let tag = match label {
        Some(s) => s.to_owned(),
        None => loop {
            let s = format!("v{}.{}.{}", number.major, number.minor, number.patch);
            if !conn.prepare("SELECT 1 FROM module_index_release_tags WHERE index_id=?1 AND branch=?2 AND tag=?3")?
                .exists(params![index,branch,s])? {break s}
            number = number.checked_bumped(Increment::Patch).ok_or_else(|| {
            AddTagError::Friendly("版本号超出范围".into())
        })?;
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
        )
        .map_err(|e| match e {
            AddTagError::Db(e) => e,
            // Unreachable in migration (no detached rows
            // exist yet); keep the message if it ever fires.
            AddTagError::Friendly(m) => rusqlite::Error::InvalidParameterName(m),
        })?;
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
        // An empty commit has no arrangement to keep as a
        // history version: tagging it would burn a number
        // on a version that can never publish (the publish
        // door refuses empty), so refuse here by name.
        let entries: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM module_index_entries WHERE commit_id=?1",
                [&commit],
                |r| r.get(0),
            )
            .map_err(db)?;
        if entries == 0 {
            return Err("索引为空，不能打 Tag".into());
        }
        let label = label.map(str::trim);
        if label.is_some_and(|s| {
            s.is_empty() || s.chars().count() > 32 || s.chars().any(char::is_control)
        }) {
            return Err("标签须为 1 至 32 个字符，不能包含控制字符".into());
        }
        if let Some(existing) = tx
            .query_row(
                "SELECT tag FROM module_index_release_tags WHERE commit_id=?1 AND branch=?2 AND index_id IS NOT NULL",
                params![commit, branch],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(db)?
        {
            return Err(format!("当前提交已有 Tag {existing}"));
        }
        let tag = add_tag(&tx, index, &branch, &commit, label).map_err(|e| match e {
            AddTagError::Friendly(m) => m,
            AddTagError::Db(rusqlite::Error::SqliteFailure(ref err, _))
                if err.extended_code == 2067 =>
            {
                "标签名已使用".to_string()
            }
            AddTagError::Db(e) => db(e),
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
        // A label is presentation text; the numeric identity is immutable.
        let changed = self.conn.execute(
            "UPDATE module_index_release_tags SET tag=?2 WHERE id=?1
             AND NOT EXISTS(SELECT 1 FROM showroom_releases a JOIN showroom_releases b
                ON a.showroom_id=b.showroom_id JOIN module_index_release_tags other ON other.id=b.release_id
                WHERE a.release_id=?1 AND b.release_id<>?1 AND other.tag=?2)",
            params![id,label],
        ).map_err(|e|match e {
            rusqlite::Error::SqliteFailure(ref err,_) if err.extended_code==2067 => "标签名已使用".into(),
            _ => db(e)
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
        self.publish_local_release_checked(index_id, branch, commit_id, owner, false)
    }

    pub fn publish_local_release_checked(
        &mut self,
        index_id: &str,
        branch: &str,
        commit_id: &str,
        owner: &str,
        allow_missing: bool,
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
        if !allow_missing && !missing.is_empty() {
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
            None => add_tag(&tx, index_id, branch, commit_id, None)
                .map_err(|e| e.to_string())?,
        };
        // Self-heal dangling links first: a showroom row
        // deleted out from under its release links used to
        // be picked as `prior` forever, and every later
        // publish died on "restore it from the recycle bin"
        // for a presentation that no longer exists anywhere.
        tx.execute(
            "DELETE FROM showroom_release_shortcuts
             WHERE showroom_id NOT IN (SELECT id FROM showroom)",
            [],
        )
        .map_err(db)?;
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
            JOIN module_index_commits c ON c.id=t.commit_id
            WHERE COALESCE(t.index_id,c.index_id)=?1 AND t.branch=?2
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
        if tx.prepare(
            "SELECT 1 FROM showroom_releases r JOIN module_index_release_tags t ON t.id=r.release_id
             WHERE r.showroom_id=?1 AND r.release_id<>?2 AND t.tag=?3",
        ).map_err(db)?.exists(params![show, release.id, release.tag]).map_err(db)? {
            return Err("演示中已有同名版本，请先重命名 Tag".into());
        }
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
    /// Local wall only. A shortcut owns neither a release nor a presentation.
    pub fn add_release_shortcut(&self, show: &str, release: &str) -> Result<bool, String> {
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        self.get_showroom_release(show, release)?.ok_or("演示版本不存在")?;
        let added = tx.execute(
            "INSERT INTO showroom_release_shortcuts(showroom_id,release_id)
             VALUES(?1,?2) ON CONFLICT DO NOTHING",
            params![show, release],
        ).map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(added != 0)
    }

    pub fn remove_release_shortcut(&self, id: &str) -> Result<(), String> {
        let (show, release) = id.split_once('@').ok_or("快捷方式不存在")?;
        let count = self.conn.execute(
            "DELETE FROM showroom_release_shortcuts WHERE showroom_id=?1 AND release_id=?2",
            params![show, release],
        ).map_err(db)?;
        if count == 0 {
            return Err("快捷方式不存在".into());
        }
        Ok(())
    }

    pub fn release_shortcuts(&self) -> Result<Vec<(String, String, String)>, String> {
        let mut stmt = self.conn.prepare(
            "SELECT s.showroom_id,s.release_id,t.commit_id
             FROM showroom_release_shortcuts s
             JOIN showroom_releases r
               ON r.showroom_id=s.showroom_id AND r.release_id=s.release_id
             JOIN module_index_release_tags t ON t.id=s.release_id
             ORDER BY s.rowid DESC",
        ).map_err(db)?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(db)?;
        rows.collect::<Result<_,_>>().map_err(db)
    }

    /// How many wall shortcuts point at one show (or, with
    /// `release`, at one of its versions): the delete /
    /// purge confirmations name the number so removing a
    /// version never silently takes its shortcut with it.
    pub fn release_shortcut_count(
        &self,
        show: &str,
        release: Option<&str>,
    ) -> Result<usize, String> {
        let n: i64 = match release {
            Some(release) => self.conn.query_row(
                "SELECT COUNT(*) FROM showroom_release_shortcuts
                 WHERE showroom_id=?1 AND release_id=?2",
                params![show, release],
                |r| r.get(0),
            ),
            None => self.conn.query_row(
                "SELECT COUNT(*) FROM showroom_release_shortcuts WHERE showroom_id=?1",
                [show],
                |r| r.get(0),
            ),
        }
        .map_err(db)?;
        Ok(n.max(0) as usize)
    }

    pub fn local_release_labels(
        &self,
    ) -> Result<std::collections::HashMap<String, (String, String)>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT t.id,printf('v%d.%d.%d',major,minor,patch),tag
            FROM module_index_release_tags t WHERE t.id IN
            (SELECT canon_index_id FROM showroom UNION SELECT release_id FROM showroom_release_shortcuts)",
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
        // Clearing the default (id None) validates the
        // show too: without this, a missing or versionless
        // show died inside sync_release_anchor with a raw
        // no-rows SQLite error.
        if self.showroom_release_history(show)?.is_empty() {
            return Err("演示版本不存在".into());
        }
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
            // Explicit, not FK-cascade-only: the shortcut row
            // goes with the membership it points at.
            tx.execute(
                "DELETE FROM showroom_release_shortcuts WHERE showroom_id=?1 AND release_id=?2",
                params![show, id],
            )
            .map_err(db)?;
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

    pub fn detach_index_tag(&self, index: &str, commit: &str, branch: &str) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        ensure_index_active(&tx, index).map_err(db)?;
        let id: String = tx
            .query_row(
                "UPDATE module_index_release_tags SET index_id=NULL
            WHERE index_id=?1 AND commit_id=?2 AND branch=?3
            RETURNING id",
                params![index, commit, branch],
                |r| r.get(0),
            )
            .map_err(db)?;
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
        // Drop the first-language slot left from the
        // custom rename: it outranks the base column in
        // every display read, so a column-only reset
        // would leave the custom name standing on cards
        // and block the follow trigger thereafter.
        tx.execute(
            "DELETE FROM object_names WHERE kind='showroom' AND object_id=?1 AND lang=?2",
            params![show, self.first_lang_code()],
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
                    .find(|f| f.scope == "library" && f.parent_id == parent && f.name == name)
                {
                    Some(f) => f.id.clone(),
                    None => {
                        self.create_folder(name, parent.as_deref(), "library", None)?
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
            // Detaching a tag does not surrender its original commit.
            // Navigate to the owning workspace while it still exists.
            let workspace: Option<String> = tx.query_row(
                "SELECT i.id FROM module_index_release_tags t
                 JOIN module_index_commits c ON c.id=t.commit_id
                 JOIN module_indexes i ON i.id=COALESCE(t.index_id,c.index_id)
                 WHERE t.id=?1",
                [release],
                |row| row.get(0),
            ).optional().map_err(db)?;
            if let Some(id) = workspace {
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
            let history = self.showroom_release_history(show)?;
            let release_ids: Vec<String> = history.iter().map(|t| t.id.clone()).collect();
            for t in history {
                if self.release_source_index(&t.id)?.is_some() {
                    return Err("此演示仍有关联索引".into());
                }
                let mut commit = t.commit_id;
                let shared: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM module_index_release_tags WHERE commit_id=?1 AND id<>?2)
                     OR EXISTS(SELECT 1 FROM module_index_commits c JOIN module_indexes i
                               ON i.id=c.index_id WHERE c.id=?1)",
                    params![commit,t.id], |r| r.get(0),
                ).map_err(db)?;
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
            // The same releases may be linked from another
            // owner's show; a shared-commit copy moved the
            // tag's commit, so every linked show's anchor
            // re-syncs, not only the rebuilding one — else
            // the other show presents through a stale
            // canon_commit_id its tag no longer names.
            let mut linked: Vec<String> = Vec::new();
            for release_id in &release_ids {
                let mut stmt = tx
                    .prepare(
                        "SELECT DISTINCT showroom_id FROM showroom_releases WHERE release_id=?1",
                    )
                    .map_err(db)?;
                let rows = stmt
                    .query_map([release_id], |r| r.get::<_, String>(0))
                    .map_err(db)?;
                for row in rows {
                    let linked_show = row.map_err(db)?;
                    if !linked.contains(&linked_show) {
                        linked.push(linked_show);
                    }
                }
            }
            for linked_show in &linked {
                self.sync_release_anchor(linked_show)?;
            }
        }
        tx.commit().map_err(db)?;
        Ok(id)
    }
}

impl Store {
    pub fn missing_release_entries(
        &self,
        release: &str,
    ) -> Result<Vec<(usize, String, String, bool)>, String> {
        let mut stmt=self.conn.prepare("SELECT e.position,e.module_id,coalesce(m.name,n.name,e.module_id),x.module_id IS NOT NULL
            FROM module_index_release_tags t JOIN module_index_entries e ON e.commit_id=t.commit_id
            LEFT JOIN modules m ON m.id=e.module_id LEFT JOIN purged_module_names n ON n.module_id=e.module_id
            LEFT JOIN module_trash x ON x.module_id=e.module_id WHERE t.id=?1
            AND (x.module_id IS NOT NULL OR NOT EXISTS(SELECT 1 FROM module_versions v WHERE v.module_id=e.module_id
              AND v.kind='formal' AND NOT EXISTS(SELECT 1 FROM module_version_trash z WHERE z.version_id=v.id)
              AND NOT EXISTS(SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id)))
            ORDER BY e.position").map_err(db)?;
        let result = stmt
            .query_map([release], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .map_err(db)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db)?;
        Ok(result)
    }

    pub fn repair_release_entry(
        &self,
        release: &str,
        commit: &str,
        pos: usize,
        replacements: &[ModuleIndexEntry],
    ) -> Result<String, String> {
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        if !self
            .missing_release_entries(release)?
            .iter()
            .any(|r| r.0 == pos)
        {
            return Err("该位置已恢复或已修改".into());
        }
        // A replacement takes the missing entry's seat, so it
        // must obey the same slot rule as every other entry
        // write: one latest slot per module and one fixed
        // slot per version across the whole release. The
        // pick session cannot see the release's surviving
        // entries (its taken set is empty on this road), so
        // the guard lives here; a consumed version is not a
        // live formal either, however formal its row reads.
        let mut taken: std::collections::HashSet<(String, String)> = {
            let mut stmt = tx
                .prepare(
                    "SELECT module_id,version_id,policy_json,entry_json FROM module_index_entries
                     WHERE commit_id=?1 AND position<>?2",
                )
                .map_err(db)?;
            let rows = stmt
                .query_map(params![commit, pos], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(db)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db)?;
            rows.into_iter()
                .map(|(module_id, version_id, policy, entry_json)| {
                    // A surviving single-page entry holds its
                    // page slot, not the whole fixed slot, so
                    // a whole-group repair of the same version
                    // beside it is not a false duplicate (M2).
                    (
                        module_id,
                        index_entry_slot_key(&policy, &version_id, &entry_json),
                    )
                })
                .collect()
        };
        let mut checked = Vec::with_capacity(replacements.len());
        for row in replacements {
            let v = self
                .get_module_version(&row.version_id)?
                .filter(|v| v.trashed_ms.is_none() && v.kind == VersionKind::Formal)
                .filter(|v| {
                    resolve_version_id(&tx, &v.id).map(|id| id == v.id).unwrap_or(false)
                })
                .ok_or("请选择可用的正式版")?;
            let slot = (
                v.module_id.clone(),
                index_entry_slot_key(&row.policy_json, &v.id, &row.entry_json),
            );
            if !taken.insert(slot) {
                return Err("所选模块已在本演示中，同一版本槽不能重复".into());
            }
            checked.push(v);
        }
        let now = crate::auth::now_ms();
        let next = crate::auth::new_id("ic");
        if tx.execute("INSERT INTO module_index_commits SELECT ?1,c.index_id,t.branch,c.id,'system','修复缺失模块',?2
            FROM module_index_commits c JOIN module_index_release_tags t ON t.commit_id=c.id WHERE t.id=?3 AND c.id=?4",
            params![next,now,release,commit]).map_err(db)?!=1{return Err("版本已更新，请重新打开".into())}
        tx.execute("INSERT INTO module_index_entries SELECT ?1,CASE WHEN position>?2 THEN position+?3 ELSE position END,
            module_id,version_id,language,policy_json,entry_json FROM module_index_entries WHERE commit_id=?4 AND position<>?2",
            params![next,pos,replacements.len() as i64-1,commit]).map_err(db)?;
        for (offset, (row, v)) in replacements.iter().zip(checked.iter()).enumerate() {
            let mut payload = serde_json::json!({"module_id":v.module_id,"version_id":v.id,"entry_id":crate::auth::new_id("entry"),"language":row.language});
            if let Some(single) = entry_single_page(&row.entry_json) {
                payload["single_page"] = serde_json::json!(single);
                let object = payload.as_object_mut().expect("payload is an object");
                page_order::validate_single_page(&tx, &v.id, &row.language, &row.policy_json, object)
                    .map_err(db)?;
            }
            tx.execute(
                "INSERT INTO module_index_entries VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    next,
                    pos + offset,
                    v.module_id,
                    v.id,
                    row.language,
                    row.policy_json,
                    payload.to_string()
                ],
            )
            .map_err(db)?;
        }
        tx.execute(
            "INSERT INTO release_repair_log VALUES(?1,?2,?3)",
            params![release, commit, now],
        )
        .map_err(db)?;
        tx.execute(
            "UPDATE module_index_release_tags SET commit_id=?2 WHERE id=?1",
            params![release, next],
        )
        .map_err(db)?;
        tx.execute(
            "UPDATE showroom SET canon_commit_id=?2 WHERE canon_index_id=?1",
            params![release, next],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(next)
    }
}

impl Store {
    fn local_share_stamp(&self, id: &str) -> String {
        let Some(item) = self.get_showroom(id).ok().flatten() else {
            return String::new();
        };
        let facts = self.share_source_fingerprint("showroom", id);
        crate::store::sha256_hex(
            format!("{:?}{}{}", item.canon_commit_id, item.title, facts).as_bytes(),
        )
    }

    pub fn track_show_link(
        &self,
        hash: &str,
        server: &str,
        owner: &str,
        id: &str,
        expires: i64,
    ) -> Result<(), String> {
        let (show, release) = id.split_once('@').map_or((id, None), |(s, r)| (s, Some(r)));
        if owner.is_empty()
            || !self
                .conn
                .prepare("SELECT 1 FROM showroom_releases WHERE showroom_id=?1")
                .map_err(db)?
                .exists([show])
                .map_err(db)?
        {
            return Ok(());
        }
        let stamp = self.local_share_stamp(id);
        self.conn.execute("INSERT OR REPLACE INTO local_show_links(hash,server,owner,show_id,release_id,stamp,expires_ms)
            VALUES(?1,?2,?3,?4,?5,?6,?7)",params![hash,server,owner,show,release,stamp,expires]).map_err(db)?;
        Ok(())
    }

    pub fn pending_show_links(
        &self,
        server: &str,
        owner: &str,
    ) -> Result<Vec<(String, String, String, bool)>, String> {
        self.conn
            .execute(
                "DELETE FROM local_show_links WHERE expires_ms>0 AND expires_ms<=?1",
                [crate::auth::now_ms()],
            )
            .map_err(db)?;
        let mut stmt=self.conn.prepare("SELECT hash,show_id||coalesce('@'||release_id,''),stamp,revoked FROM local_show_links
            WHERE server=?1 AND owner=?2 ORDER BY revoked DESC").map_err(db)?;
        let mut rows = stmt.query(params![server, owner]).map_err(db)?;
        let mut updates = Vec::new();
        let mut stamps = std::collections::HashMap::new();
        while let Some(row) = rows.next().map_err(db)? {
            let id: String = row.get(1).map_err(db)?;
            let revoked: bool = row.get(3).map_err(db)?;
            let stamp = if revoked {
                String::new()
            } else {
                stamps
                    .entry(id.clone())
                    .or_insert_with(|| self.local_share_stamp(&id))
                    .clone()
            };
            if revoked || (!stamp.is_empty() && stamp != row.get::<_, String>(2).map_err(db)?) {
                updates.push((row.get(0).map_err(db)?, id, stamp, revoked))
            }
        }
        Ok(updates)
    }
    pub fn ack_show_link(&self, hash: &str, stamp: &str, gone: bool) -> Result<(), String> {
        if gone {
            self.conn
                .execute("DELETE FROM local_show_links WHERE hash=?1", [hash])
                .map_err(db)?;
        } else {
            self.conn
                .execute(
                    "UPDATE local_show_links SET stamp=?2 WHERE hash=?1 AND revoked=0",
                    params![hash, stamp],
                )
                .map_err(db)?;
        }
        Ok(())
    }
}

impl Store {
    pub fn set_showroom_cover(
        &self,
        id: &str,
        page: Option<&str>,
        image: Option<&[u8]>,
    ) -> Result<(), String> {
        if image.is_some_and(|i| i.len() > 10 * 1024 * 1024) || image.is_some() && page.is_some() {
            return Err("封面图片不得超过 10 MB".into());
        }
        self.get_showroom(id)?.ok_or("演示不存在")?;
        self.conn.execute("INSERT INTO release_preferences(showroom_id,cover_page_id,cover_image)
            VALUES(?1,?2,?3) ON CONFLICT(showroom_id) DO UPDATE SET cover_page_id=excluded.cover_page_id,
            cover_image=excluded.cover_image",params![id,page,image]).map_err(db)?;
        Ok(())
    }

    pub fn showroom_cover_choice(
        &self,
        id: &str,
    ) -> Result<(Option<String>, Option<Vec<u8>>), String> {
        self.conn
            .query_row(
                "SELECT cover_page_id,cover_image FROM release_preferences WHERE showroom_id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map(|v| v.unwrap_or_default())
            .map_err(db)
    }
}

impl Store {
    pub fn manage_index_release(
        &self,
        index: &str,
        body: &serde_json::Value,
    ) -> Result<(), String> {
        let branch = body["branch"].as_str().ok_or("缺少分支")?;
        let commit = body["commit_id"].as_str().ok_or("缺少提交")?;
        let t = self
            .release_tag_for(index, branch, commit)?
            .ok_or("标签已移除")?;
        if body["remove"] == true {
            self.detach_index_tag(index, commit, branch)
        } else {
            self.rename_release_tag(&t.id, body["label"].as_str().ok_or("缺少名称")?)
        }
    }
}
