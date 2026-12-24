//! One ordering algorithm for the wall preview, commit and module merge.
use super::*;
use std::collections::HashMap;

pub type NumberOrder = Vec<(String, Option<String>)>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum NumberEdit {
    // The slot is measured after removing the selected card.
    Place {
        slot: usize,
        increment: Increment,
        number: Option<String>,
    },
    Rename {
        number: String,
    },
    Undo,
}

fn parse(s: &str) -> Result<SemVer, String> {
    SemVer::parse_lenient(s).ok_or_else(|| format!("无效版本号 {s}"))
}
/// Manual / generated numbers stay inside i64 so every
/// storage and tag column can carry them; anything past
/// that refuses the whole operation instead of wrapping.
pub(super) const MAX_NUMBER_COMPONENT: u64 = i64::MAX as u64;

fn bump(v: SemVer, tier: Increment) -> Result<SemVer, String> {
    let next = v
        .checked_bumped(tier)
        .ok_or_else(|| "版本号超出范围".to_string())?;
    if next.major > MAX_NUMBER_COMPONENT
        || next.minor > MAX_NUMBER_COMPONENT
        || next.patch > MAX_NUMBER_COMPONENT
    {
        return Err("版本号超出范围".into());
    }
    Ok(next)
}
fn predecessor(v: SemVer) -> SemVer {
    if v.patch > 0 {
        SemVer::new(v.major, v.minor, v.patch - 1)
    } else if v.minor > 0 {
        SemVer::new(v.major, v.minor - 1, 0)
    } else {
        SemVer::new(v.major.saturating_sub(1), 0, 0)
    }
}
fn cascade(rows: &mut NumberOrder) -> Result<(), String> {
    let mut lower = None;
    for (_, label) in rows.iter_mut().rev() {
        let Some(s) = label else { continue };
        // An unparseable legacy number (e.g. 1.2.3.4) keeps
        // its original label and stands outside the cascade:
        // it neither renumbers nor forces its neighbours,
        // and it never blocks a merge or its preview.
        let Some(mut v) = SemVer::parse_lenient(s) else { continue };
        if let Some(base) = lower {
            if v <= base {
                v = bump(base, Increment::Patch)?;
                *s = v.to_string();
            }
        }
        lower = Some(v);
    }
    Ok(())
}

pub fn plan_number_edit(
    before: &NumberOrder,
    id: &str,
    edit: &NumberEdit,
) -> Result<NumberOrder, String> {
    let mut rows = before.clone();
    let old = rows.iter().position(|v| v.0 == id).ok_or("版本已变化")?;
    let (_, original) = rows.remove(old);
    let exact = |s: &str| {
        let v = SemVer::parse(s.trim()).map_err(|_| "请输入 X.Y.Z 格式的版本号".to_owned())?;
        if v.major > MAX_NUMBER_COMPONENT
            || v.minor > MAX_NUMBER_COMPONENT
            || v.patch > MAX_NUMBER_COMPONENT
        {
            return Err("版本号超出范围".to_owned());
        }
        Ok(v)
    };
    let (slot, n) = match edit {
        NumberEdit::Rename { number } => {
            let n = exact(number)?;
            let previous = parse(original.as_deref().ok_or("请先转正")?)
                .map_err(|e| format!("{e}（版本 {id}），请先修正该卡的版本号"))?;
            if previous == n {
                return Ok(before.clone());
            }
            // A tie belongs immediately above the selected card and is bumped.
            let mut slot = rows.len();
            for (i, (_, label)) in rows.iter().enumerate() {
                if let Some(v) = label.as_deref().and_then(SemVer::parse_lenient) {
                    if v < n {
                        slot = i;
                        break;
                    }
                }
            }
            (slot, n)
        }
        NumberEdit::Place {
            slot,
            increment,
            number,
        } => {
            if *slot > rows.len() {
                return Err("插入位置已变化".into());
            }
            let below = rows[*slot..]
                .iter()
                .find_map(|r| r.1.as_deref().and_then(SemVer::parse_lenient));
            let above = rows[..*slot]
                .iter()
                .rev()
                .find_map(|r| r.1.as_deref().and_then(SemVer::parse_lenient));
            let n = if let Some(custom) = number {
                let v = exact(custom)?;
                if below.is_some_and(|b| v <= b) {
                    return Err("版本号必须大于下方正式版本".into());
                }
                v
            } else if let Some(base) = below {
                bump(base, *increment)?
            } else if let Some(base) = above {
                predecessor(base)
            } else {
                original
                    .as_deref()
                    .map(parse)
                    .transpose()?
                    .unwrap_or(SemVer::new(1, 0, 0))
            };
            (*slot, n)
        }
        NumberEdit::Undo => return Err("撤销需读取已保存的编号".into()),
    };
    rows.insert(slot, (id.to_owned(), Some(n.to_string())));
    cascade(&mut rows)?;
    Ok(rows)
}

pub(super) fn labels(versions: &[ModuleVersion]) -> NumberOrder {
    versions
        .iter()
        .map(|v| (v.id.clone(), v.number.clone()))
        .collect()
}
fn invalid(s: String) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(s)
}

// Free changed numbers inside this transaction before swaps. The active-number
// triggers remain enabled throughout, including when two modules collide.
fn apply(db: &Connection, before: &NumberOrder, after: &NumberOrder) -> rusqlite::Result<()> {
    let old: HashMap<_, _> = before.iter().map(|(id, n)| (id, n)).collect();
    if after.len() != old.len() || after.iter().any(|(id, _)| !old.contains_key(id)) {
        return Err(invalid("版本列表已变化".into()));
    }
    for (id, n) in after {
        if old[id] != n && old[id].is_some() {
            db.execute(
                "UPDATE module_versions SET kind='draft',number=NULL WHERE id=?1",
                [id],
            )?;
        }
    }
    for (pos, (id, n)) in after.iter().enumerate() {
        if old[id] != n {
            db.execute("UPDATE module_versions SET kind=CASE WHEN ?2 IS NULL THEN 'draft' ELSE 'formal' END,number=?2 WHERE id=?1",params![id,n])?;
        }
        db.execute(
            "UPDATE module_versions SET position=?2 WHERE id=?1 AND position<>?2",
            params![id, pos],
        )?;
    }
    Ok(())
}
pub(super) fn stamp(db: &Connection, id: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO module_number_edits VALUES(?1,?2)",
        params![id, crate::auth::now_ms()],
    )?;
    Ok(())
}

pub(super) fn revise(
    db: &Connection,
    module: &str,
    id: &str,
    before: &NumberOrder,
    edit: &NumberEdit,
) -> rusqlite::Result<()> {
    let latest = latest_active_formal_version(db, module)?.map(|v| v.id);
    let after = if matches!(edit, NumberEdit::Undo) {
        let snapshot: String = db
            .query_row(
                "SELECT snapshot FROM module_number_undo WHERE module_id=?1",
                [module],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| invalid("没有可撤销的改号".into()))?;
        let (old, expected, edited, time): (NumberOrder, NumberOrder, String, Option<i64>) =
            serde_json::from_str(&snapshot).map_err(|e| invalid(e.to_string()))?;
        if expected != *before {
            return Err(invalid("版本列表已变化，无法撤销".into()));
        }
        if old.iter().any(|r| r.0 == edited && r.1.is_none()) {
            paste_module::guard_exact_departure(db, &edited)?;
        }
        db.execute(
            "DELETE FROM module_number_edits WHERE version_id=?1",
            [&edited],
        )?;
        if let Some(ms) = time {
            db.execute(
                "INSERT INTO module_number_edits VALUES(?1,?2)",
                params![edited, ms],
            )?;
        }
        db.execute(
            "DELETE FROM module_number_undo WHERE module_id=?1",
            [module],
        )?;
        old
    } else {
        let after = plan_number_edit(before, id, edit).map_err(invalid)?;
        if after == *before {
            return Ok(());
        }
        let time: Option<i64> = db
            .query_row(
                "SELECT edited_ms FROM module_number_edits WHERE version_id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let snapshot = serde_json::to_string(&(before, &after, id, time))
            .map_err(|e| invalid(e.to_string()))?;
        db.execute(
            "INSERT OR REPLACE INTO module_number_undo VALUES(?1,?2)",
            params![module, snapshot],
        )?;
        if before.iter().any(|r| r.0 == id && r.1.is_none()) {
            publish_pending_page_revisions_for_version_tx(db, id)?;
        }
        if before.iter().find(|r| r.0 == id) != after.iter().find(|r| r.0 == id) {
            stamp(db, id)?;
        }
        after
    };
    apply(db, before, &after)?;
    refresh_in_use_pin_tx(db, module)?;
    if let Some((new, _)) = after.iter().find(|r| r.1.is_some()) {
        record_auto_update_if_latest_moved(db, module, new, latest.as_deref())?;
    }
    Ok(())
}

pub(super) fn merge_plan(
    db: &Connection,
    target: &str,
    source: &str,
) -> rusqlite::Result<(NumberOrder, NumberOrder)> {
    merge_plan_excluding(db, target, source, None)
}

/// The merge plan with one version already consumed — the
/// simple-bind preview: the source formal gives its
/// languages to the anchor and leaves the wall, so the
/// remaining cards re-seat and cascade without it. The
/// plain-merge preview (all versions move in) is a
/// different result and must never stand in for this one.
pub(super) fn merge_plan_excluding(
    db: &Connection,
    target: &str,
    source: &str,
    exclude: Option<&str>,
) -> rusqlite::Result<(NumberOrder, NumberOrder)> {
    let mut versions = list_versions(db, target)?;
    versions.extend(list_versions(db, source)?);
    if let Some(exclude) = exclude {
        versions.retain(|v| v.id != exclude);
    }
    let mut stmt=db.prepare("SELECT v.id,e.edited_ms FROM module_versions v JOIN module_number_edits e ON e.version_id=v.id WHERE v.module_id IN (?1,?2)")?;
    let times = stmt
        .query_map(params![target, source], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;
    versions.sort_by_cached_key(|v| {
        std::cmp::Reverse((
            if v.number.is_some() {
                times.get(&v.id).copied().unwrap_or(v.created_ms)
            } else {
                v.created_ms
            },
            v.number.as_deref().and_then(SemVer::parse_lenient),
            v.created_ms,
        ))
    });
    let before = labels(&versions);
    let mut after = before.clone();
    cascade(&mut after).map_err(invalid)?;
    Ok((before, after))
}

/// Whether the undo menu seat can actually fire: a saved
/// snapshot exists AND the wall still equals the result it
/// recorded. Anything else is stale and the seat greys.
pub(super) fn undo_available(db: &Connection, module: &str) -> rusqlite::Result<bool> {
    let snapshot: Option<String> = db
        .query_row(
            "SELECT snapshot FROM module_number_undo WHERE module_id=?1",
            [module],
            |r| r.get(0),
        )
        .optional()?;
    let Some(snapshot) = snapshot else { return Ok(false) };
    let Ok((_, expected, _, _)) =
        serde_json::from_str::<(NumberOrder, NumberOrder, String, Option<i64>)>(&snapshot)
    else {
        return Ok(false);
    };
    Ok(labels(&list_versions(db, module)?) == expected)
}

pub(super) fn merge_order(db: &Connection, target: &str, source: &str) -> rusqlite::Result<()> {
    let (before, after) = merge_plan(db, target, source)?;
    apply(db, &before, &after)?;
    db.execute(
        "DELETE FROM module_number_undo WHERE module_id IN (?1,?2)",
        params![target, source],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rows(labels: &[&str]) -> NumberOrder {
        labels
            .iter()
            .enumerate()
            .map(|(i, s)| (i.to_string(), (!s.is_empty()).then(|| s.to_string())))
            .collect()
    }
    fn place(slot: usize) -> NumberEdit {
        NumberEdit::Place {
            slot,
            increment: Increment::Patch,
            number: None,
        }
    }
    #[test]
    fn promotion_skips_drafts_and_stops_at_gap() {
        let before = rows(&["1.0.8", "1.0.3", "1.0.2", "", "", "1.0.1"]);
        assert_eq!(
            plan_number_edit(&before, "3", &place(3)).unwrap(),
            rows(&["1.0.8", "1.0.4", "1.0.3", "1.0.2", "", "1.0.1"])
        );
        assert_eq!(
            plan_number_edit(&rows(&["", ""]), "0", &place(0)).unwrap(),
            rows(&["1.0.0", ""])
        );
        assert_eq!(
            plan_number_edit(&rows(&["0.0.0", ""]), "1", &place(1)).unwrap(),
            rows(&["0.0.1", "0.0.0"])
        );
        assert!(
            plan_number_edit(&rows(&["", "0.0.18446744073709551615"]), "0", &place(0)).is_err()
        );
    }
    #[test]
    fn rename_reseats_and_undo_restores_all_numbers_and_times() {
        let mut db = Connection::open_in_memory().unwrap();
        install(&db).unwrap();
        db.execute_batch("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1);
        INSERT INTO module_versions VALUES ('a','m','formal','1.9.0',3,0,''),('b','m','formal','1.10.0',2,1,''),('c','m','formal','1.8.0',1,2,'');
        INSERT INTO module_number_edits VALUES ('b',10),('c',11);").unwrap();
        let tx = db.transaction().unwrap();
        let wall = || labels(&list_versions(&tx, "m").unwrap());
        let initial = wall();
        assert_eq!(initial[0].0, "b");
        revise(
            &tx,
            "m",
            "c",
            &initial,
            &NumberEdit::Rename {
                number: "v1.10.0".into(),
            },
        )
        .unwrap();
        assert_eq!(
            wall(),
            vec![
                ("b".into(), Some("1.10.1".into())),
                ("c".into(), Some("1.10.0".into())),
                ("a".into(), Some("1.9.0".into()))
            ]
        );
        let time = |id: &str| {
            tx.query_row(
                "SELECT edited_ms FROM module_number_edits WHERE version_id=?1",
                [id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
        };
        assert_eq!(time("b"), 10);
        assert!(time("c") > 11);
        revise(&tx, "m", "c", &wall(), &NumberEdit::Undo).unwrap();
        assert_eq!(wall(), initial);
        assert_eq!(time("c"), 11);
        tx.commit().unwrap();
    }
    #[test]
    fn merge_uses_revision_time_over_creation_and_interleaves_drafts() {
        let mut db = Connection::open_in_memory().unwrap();
        install(&db).unwrap();
        db.execute_batch("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1),('s','S','',2);
        INSERT INTO module_versions VALUES ('a','m','formal','1.0.0',1,0,''),('b','s','formal','2.0.0',2,0,''),('d','s','draft',NULL,3,1,'');
        INSERT INTO module_number_edits VALUES ('a',4);").unwrap();
        merge_modules(
            &mut db,
            &ModuleMergeRequest {
                source_module_id: "s".into(),
                target_module_id: "m".into(),
            },
        )
        .unwrap();
        assert_eq!(
            labels(&list_versions(&db, "m").unwrap()),
            vec![
                ("a".into(), Some("2.0.1".into())),
                ("d".into(), None),
                ("b".into(), Some("2.0.0".into()))
            ]
        );
    }
    #[test]
    fn unparseable_number_keeps_label_and_never_blocks_merge_or_preview() {
        let mut db = Connection::open_in_memory().unwrap();
        install(&db).unwrap();
        db.execute_batch("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1),('s','S','',2);
        INSERT INTO module_versions VALUES ('a','m','formal','1.2.3.4',5,0,''),('b','s','formal','1.0.0',4,0,''),('c','m','formal','1.0.0',3,1,'');").unwrap();
        let (_, after) = merge_plan(&db, "m", "s").unwrap();
        assert!(after.iter().any(|r| r.0 == "a" && r.1.as_deref() == Some("1.2.3.4")));
        merge_modules(
            &mut db,
            &ModuleMergeRequest {
                source_module_id: "s".into(),
                target_module_id: "m".into(),
            },
        )
        .unwrap();
        let wall = labels(&list_versions(&db, "m").unwrap());
        assert!(wall.iter().any(|r| r.0 == "a" && r.1.as_deref() == Some("1.2.3.4")));
        // Manual numbers past the storage cap refuse whole.
        assert!(plan_number_edit(
            &rows(&["1.0.0"]),
            "0",
            &NumberEdit::Rename { number: "18446744073709551615.0.0".into() },
        )
        .is_err());
    }
}
