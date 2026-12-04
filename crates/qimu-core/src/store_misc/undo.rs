//! Undo snapshots & restores: the store faces of the client's
//! session undo (Ctrl+Z). Also home of `empty_deck_bytes`, the
//! zero-slide package the receiving-version face materializes.

use crate::auth::{new_id, now_ms};
use crate::model::IndexEntry;
use crate::store::*;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;

impl Store {
    // ---------- undo snapshots & restores (client Ctrl+Z) ----------
    //
    // The client's session undo stack holds pre-operation
    // snapshots taken through these faces; the restores here are
    // the ONLY writers that consume them. Every restore is one
    // transaction and checks its guards before writing: a
    // snapshot whose world has moved on (the target draft edited
    // again, an object purged from the trash, a folder id
    // re-created) is refused with a user-readable reason and
    // writes nothing — an undo must never half-land.

    const VERSION_SNAP_COLS: &'static str = "id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, lang";

    fn row_to_version_snap(r: &rusqlite::Row) -> rusqlite::Result<VersionRowSnap> {
        Ok(VersionRowSnap {
            id: r.get(0)?,
            rendition_id: r.get(1)?,
            semver: r.get(2)?,
            major: r.get(3)?,
            minor: r.get(4)?,
            patch: r.get(5)?,
            basis_revision: r.get(6)?,
            author: r.get(7)?,
            note: r.get(8)?,
            created_ms: r.get(9)?,
            fragment_hash: r.get(10)?,
            page_count: r.get(11)?,
            pages_json: r.get(12)?,
            text_all: r.get(13)?,
            status: r.get(14)?,
            scripts_json: r.get(15)?,
            lang: r.get(16)?,
        })
    }

    fn version_snap_on(conn: &Connection, id: &str) -> SResult<Option<VersionRowSnap>> {
        conn.query_row(
            &format!(
                "SELECT {} FROM versions WHERE id=?1",
                Self::VERSION_SNAP_COLS
            ),
            params![id],
            Self::row_to_version_snap,
        )
        .optional()
        .map_err(db_err)
    }

    /// The content fields two snapshots of one version row are
    /// compared on: identity / provenance columns (author,
    /// created_ms, semver) cannot change in place, so equality
    /// of the mutable payload is what "unchanged since the
    /// snapshot" means.
    fn version_snap_same(a: &VersionRowSnap, b: &VersionRowSnap) -> bool {
        a.fragment_hash == b.fragment_hash
            && a.page_count == b.page_count
            && a.pages_json == b.pages_json
            && a.text_all == b.text_all
            && a.scripts_json == b.scripts_json
            && a.status == b.status
    }

    fn object_exists_on(conn: &Connection, kind: &str, id: &str) -> SResult<bool> {
        let table = match kind {
            "unit" => "units",
            "version" => "versions",
            "index" => "indexes_tbl",
            "showroom" => "showroom",
            other => return Err(format!("unknown trash kind: {other}")),
        };
        conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?1)"),
            params![id],
            |r| r.get(0),
        )
        .map_err(db_err)
    }

    /// Every unit's wall position (see UnitPosition).
    pub fn snapshot_unit_positions(&self) -> SResult<Vec<UnitPosition>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, folder_id, sort FROM units")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(UnitPosition {
                    id: r.get(0)?,
                    folder_id: r.get(1)?,
                    sort: r.get(2)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Write a unit-position snapshot back: each listed unit
    /// regains its recorded home and seat. Units created since
    /// the snapshot are not in it and keep their seats (their
    /// relative order against the restored set can shift — the
    /// snapshot predates them); units deleted since are skipped
    /// by the UPDATE itself.
    pub fn restore_unit_positions(&self, rows: &[UnitPosition]) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for row in rows {
            tx.execute(
                "UPDATE units SET folder_id=?2, sort=?3 WHERE id=?1",
                params![row.id, row.folder_id, row.sort],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Guarded form of `restore_unit_positions` (multi-open
    /// §4.5): `expect` is the post-operation image the undo
    /// entry recorded — the state this restore presumes the
    /// library is still in. Inside the same transaction, every
    /// unit `expect` names that still exists must still sit at
    /// its recorded home and seat; a unit moved since (in
    /// another window on this library, the case this guard
    /// exists for) refuses the whole restore and writes
    /// nothing, instead of silently overwriting the newer
    /// order. Units created since the snapshot are not in
    /// `expect` and are never compared (they keep their seats,
    /// the unchecked restore's doctrine); units deleted since
    /// are skipped, as the UPDATE itself skips them.
    pub fn restore_unit_positions_checked(
        &self,
        rows: &[UnitPosition],
        expect: &[UnitPosition],
    ) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let current = Self::unit_positions_on(&tx)?;
        let cur: std::collections::HashMap<&str, (Option<&str>, i64)> = current
            .iter()
            .map(|p| (p.id.as_str(), (p.folder_id.as_deref(), p.sort)))
            .collect();
        let mut diverged = 0usize;
        for e in expect {
            if let Some(c) = cur.get(e.id.as_str()) {
                if *c != (e.folder_id.as_deref(), e.sort) {
                    diverged += 1;
                }
            }
        }
        if diverged > 0 {
            return Err(format!(
                "位置已在其他窗口发生变化（{diverged} 个内容块的位置不同），撤销已取消，以免覆盖新的排序"
            ));
        }
        for row in rows {
            tx.execute(
                "UPDATE units SET folder_id=?2, sort=?3 WHERE id=?1",
                params![row.id, row.folder_id, row.sort],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Every index's overview seat (see IndexPosition).
    pub fn snapshot_index_positions(&self) -> SResult<Vec<IndexPosition>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, seat FROM indexes_tbl")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(IndexPosition {
                    id: r.get(0)?,
                    seat: r.get(1)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Guarded seat restore (multi-open §4.5, the
    /// `restore_unit_positions_checked` doctrine over seats):
    /// `expect` is the post-reseat image the undo entry
    /// recorded; inside the same transaction, every index
    /// `expect` names that still exists must still sit at its
    /// recorded seat — an index reseated since (in another
    /// window on this library) refuses the whole restore and
    /// writes nothing. Only seats are compared and written:
    /// a rehome in between is not this restore's business
    /// (and itself cleared the seat, which the comparison
    /// reads as a divergence like any other seat change).
    /// Indexes created since the snapshot are not in `expect`
    /// and are never compared; indexes deleted since are
    /// skipped, as the UPDATE itself skips them.
    pub fn restore_index_positions_checked(
        &self,
        rows: &[IndexPosition],
        expect: &[IndexPosition],
    ) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let current = Self::index_positions_on(&tx)?;
        let cur: std::collections::HashMap<&str, i64> = current
            .iter()
            .map(|p| (p.id.as_str(), p.seat))
            .collect();
        let mut diverged = 0usize;
        for e in expect {
            if let Some(c) = cur.get(e.id.as_str()) {
                if *c != e.seat {
                    diverged += 1;
                }
            }
        }
        if diverged > 0 {
            return Err(format!(
                "位置已在其他窗口发生变化（{diverged} 个索引的位置不同），撤销已取消，以免覆盖新的排序"
            ));
        }
        for row in rows {
            tx.execute(
                "UPDATE indexes_tbl SET seat=?2 WHERE id=?1",
                params![row.id, row.seat],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Every index's overview seat, read through `conn` (the
    /// transaction-aware twin of `snapshot_index_positions`).
    fn index_positions_on(conn: &Connection) -> SResult<Vec<IndexPosition>> {
        let mut stmt = conn
            .prepare("SELECT id, seat FROM indexes_tbl")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(IndexPosition {
                    id: r.get(0)?,
                    seat: r.get(1)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Every unit's wall position, read through `conn` (the
    /// transaction-aware twin of `snapshot_unit_positions`, so a
    /// guarded restore compares against the state inside its
    /// own transaction).
    fn unit_positions_on(conn: &Connection) -> SResult<Vec<UnitPosition>> {
        let mut stmt = conn
            .prepare("SELECT id, folder_id, sort FROM units")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(UnitPosition {
                    id: r.get(0)?,
                    folder_id: r.get(1)?,
                    sort: r.get(2)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// One version row, verbatim (see VersionRowSnap).
    pub fn snapshot_version_row(&self, version_id: &str) -> SResult<VersionRowSnap> {
        Self::version_snap_on(&self.conn, version_id)?
            .ok_or_else(|| "版本不存在".to_string())
    }

    /// The version a `merge_unit_page_into` pre-image must name
    /// for this unit, resolved by the merge's own endpoint rule
    /// so the snapshot names exactly the row the merge is about
    /// to touch: the lead rendition's unnumbered working draft
    /// when one exists (the merge extends it in place);
    /// otherwise the latest version — a numbered draft head,
    /// which the merge likewise extends in place, or the
    /// published head, which the merge leaves untouched while
    /// seeding a working draft from it (the snapshot then names
    /// the head, and the merge's product is the seeded row the
    /// undo deletes).
    pub fn snapshot_working_version(
        &self,
        unit_id: &str,
    ) -> SResult<Option<VersionRowSnap>> {
        let rends = self.list_renditions(unit_id)?;
        let Some(rend) = rends.first() else {
            return Ok(None);
        };
        if let Some(w) = self.working_version(&rend.id)? {
            return Ok(Some(self.snapshot_version_row(&w.id)?));
        }
        let Some(ver) = self.latest_version(&rend.id)? else {
            return Ok(None);
        };
        Ok(Some(self.snapshot_version_row(&ver.id)?))
    }

    /// The receiving endpoint for a page move INTO this
    /// unit (the page wall's and the folder tree's move
    /// landings birth a blank block and move pages into
    /// it): when the unit holds any version at all, the
    /// answer is snapshot_working_version's, verbatim —
    /// the working draft when one exists, else the latest
    /// version, and the move's own governance (draft /
    /// working endpoints only) judges it from there. When
    /// the unit holds NO version — the blank block
    /// `create_unit` births, which inserts the unit row
    /// alone (no rendition, no version; that empty state
    /// is the standing product shape and create_unit does
    /// not change) — the snapshot above is None and the
    /// landing used to die on it ("no working version").
    /// Birth the missing floor instead: the lead
    /// rendition (the import funnel's default form, the
    /// unit's lead language) when the unit has none, then
    /// an unnumbered working draft with an EMPTY page
    /// sequence on it, in seed_working_draft's row shape
    /// (semver '', -1 number parts, status 'working').
    /// The draft's fragment is the minimal zero-slide
    /// package (empty_deck_bytes): the page machinery
    /// reads the version through version_page_packages,
    /// whose split of that package yields zero singles —
    /// an empty version, readable as-is — where an empty
    /// fragment hash would earn the not-yet-materialized
    /// refusal the lazy wrapper lives under. The first
    /// move into the draft rebuilds its fragment from the
    /// landed pages, so the placeholder never travels.
    pub fn ensure_receiving_version(
        &self,
        unit_id: &str,
        author: &str,
    ) -> SResult<VersionRowSnap> {
        if let Some(snap) = self.snapshot_working_version(unit_id)? {
            return Ok(snap);
        }
        let unit = self.get_unit(unit_id)?;
        let rends = self.list_renditions(unit_id)?;
        let rend = match rends.first() {
            Some(r) => r.clone(),
            None => self.get_or_create_rendition(unit_id, "标准", &unit.lead_lang)?,
        };
        let hash = self.file_put(&empty_deck_bytes()?)?;
        let id = new_id("ver");
        self.conn
            .execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, lang) VALUES(?1,?2,'',-1,-1,-1,?3,?4,'',?5,?6,0,'[]','','working','[]',?7)",
                params![
                    id,
                    rend.id,
                    unit.current_revision,
                    author,
                    now_ms(),
                    hash,
                    // Birth language stamp (per-version
                    // language model, user ruling 2026-12-03):
                    // a brand-new receiving draft takes its
                    // rendition's birth language.
                    rend.lang.clone()
                ],
            )
            .map_err(db_err)?;
        self.snapshot_version_row(&id)
    }

    /// One version's page-id sequence, in order (redo
    /// support): the capture a draft-reorder undo takes of the
    /// CURRENT sequence before re-running the reorder with the
    /// old one, so the redo entry can name the post-drag order
    /// it must restore. Read through `get_version`, the same
    /// parse the reorder itself validates against.
    pub fn snapshot_version_page_ids(&self, version_id: &str) -> SResult<Vec<String>> {
        let ver = self.get_version(version_id)?;
        Ok(ver.pages.iter().map(|p| p.id.clone()).collect())
    }

    /// The full pre-image of one unit (see UnitSnapshot).
    /// Versions are read raw per rendition — NOT through
    /// list_versions, whose trash-overlay filter would drop a
    /// trashed version the dissolve still removes (and the
    /// resurrection must therefore bring back).
    pub fn snapshot_unit(&self, unit_id: &str) -> SResult<UnitSnapshot> {
        let unit = self.get_unit(unit_id)?;
        let renditions = self.list_renditions(unit_id)?;
        let mut versions: Vec<VersionRowSnap> = Vec::new();
        for rend in &renditions {
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT {} FROM versions WHERE rendition_id=?1 ORDER BY created_ms, rowid",
                    Self::VERSION_SNAP_COLS
                ))
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![rend.id], Self::row_to_version_snap)
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            versions.extend(rows);
        }
        let mut version_tags: Vec<VerTagRec> = Vec::new();
        for ver in &versions {
            version_tags.extend(self.list_version_tags(&ver.id)?);
        }
        let bindings = self.list_page_bindings(unit_id)?;
        let attachments = self
            .list_attachments(unit_id)?
            .into_iter()
            .filter(|a| a.parent_type == "unit")
            .collect();
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, kind, object_id, title, origin, deleted_by, deleted_ms FROM trash_items WHERE (kind='unit' AND object_id=?1) OR (kind='version' AND object_id IN (SELECT v.id FROM versions v JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id=?1))",
            )
            .map_err(db_err)?;
        let trash_rows = stmt
            .query_map(params![unit_id], |r| {
                Ok(TrashRec {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    object_id: r.get(2)?,
                    title: r.get(3)?,
                    origin: r.get(4)?,
                    deleted_by: r.get(5)?,
                    deleted_ms: r.get(6)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(UnitSnapshot {
            unit,
            renditions,
            versions,
            version_tags,
            bindings,
            attachments,
            trash_rows,
        })
    }

    /// Insert a unit snapshot's rows (the resurrection half of
    /// `undo_merge`), on a caller-provided handle inside its
    /// transaction. Callers verify absence first; the inserts
    /// are plain, so a colliding id fails the whole undo rather
    /// than overwriting a live row.
    fn insert_unit_snapshot(tx: &Connection, snap: &UnitSnapshot) -> SResult<()> {
        let u = &snap.unit;
        tx.execute(
            "INSERT INTO units(id, name, folder_id, group_id, maintainer, lead_lang, description, current_revision, created_ms, sort) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                u.id,
                u.name,
                u.folder_id,
                u.group_id,
                u.maintainer,
                u.lead_lang,
                u.description,
                u.current_revision,
                u.created_ms,
                u.sort
            ],
        )
        .map_err(db_err)?;
        for r in &snap.renditions {
            tx.execute(
                "INSERT INTO renditions(id, unit_id, form, lang) VALUES(?1,?2,?3,?4)",
                params![r.id, r.unit_id, r.form, r.lang],
            )
            .map_err(db_err)?;
        }
        for v in &snap.versions {
            tx.execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, published_ms, lang) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
                params![
                    v.id,
                    v.rendition_id,
                    v.semver,
                    v.major,
                    v.minor,
                    v.patch,
                    v.basis_revision,
                    v.author,
                    v.note,
                    v.created_ms,
                    v.fragment_hash,
                    v.page_count,
                    v.pages_json,
                    v.text_all,
                    v.status,
                    v.scripts_json,
                    // Resurrection restores the row as it was;
                    // the snapshot record carries no publish
                    // stamp, so the Store::open backfill rule
                    // applies: created_ms for published states.
                    if v.status == "normal" || v.status == "recalled" {
                        v.created_ms
                    } else {
                        0
                    },
                    // The row's own language stamp, restored
                    // verbatim from the snapshot.
                    v.lang.clone()
                ],
            )
            .map_err(db_err)?;
        }
        for t in &snap.version_tags {
            tx.execute(
                "INSERT INTO version_tags(id, version_id, dim, value, strength, author) VALUES(?1,?2,?3,?4,?5,?6)",
                params![t.id, t.version_id, t.dim, t.value, t.strength, t.author],
            )
            .map_err(db_err)?;
        }
        for b in &snap.bindings {
            tx.execute(
                "INSERT INTO page_bindings(id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                params![
                    b.id,
                    b.unit_id,
                    b.from_version_id,
                    b.from_slot,
                    b.to_version_id,
                    b.to_slot,
                    b.kind,
                    b.author,
                    b.created_ms,
                    b.from_page_id,
                    b.to_page_id,
                    b.lang,
                    b.sort
                ],
            )
            .map_err(db_err)?;
        }
        for a in &snap.attachments {
            tx.execute(
                "INSERT INTO attachments(id, parent_type, parent_id, filename, hash, size, uploader, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    a.id,
                    a.parent_type,
                    a.parent_id,
                    a.filename,
                    a.hash,
                    a.size,
                    a.uploader,
                    a.created_ms
                ],
            )
            .map_err(db_err)?;
        }
        for t in &snap.trash_rows {
            // OR IGNORE mirrors trash_add's idempotence: a row
            // for the same object minted after the dissolve (the
            // object cannot have been re-trashed — it did not
            // exist — but a same-(kind, object) row is the one
            // collision that must never fail a resurrection).
            tx.execute(
                "INSERT OR IGNORE INTO trash_items(id, kind, object_id, title, origin, deleted_by, deleted_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    t.id, t.kind, t.object_id, t.title, t.origin, t.deleted_by, t.deleted_ms
                ],
            )
            .map_err(db_err)?;
        }
        Ok(())
    }

    /// Undo a `merge_unit_page_into`: restore the target draft
    /// to its pre-merge row and resurrect the dissolved source
    /// unit from its snapshot. `pre` is the target's working
    /// version before the merge (the merge's own resolution,
    /// see snapshot_working_version); `post` is the draft the
    /// merge returned. When pre and post are the same row the
    /// merge extended a draft in place and the undo writes the
    /// pre-image back; when they differ the merge seeded a
    /// working draft over the published head and extended that,
    /// and the undo deletes the seeded row (the published head
    /// was never touched). Guards, all before any write: the
    /// post row must still equal its snapshot (a draft edited
    /// after the merge refuses — restoring would silently
    /// discard that edit); a seeded draft must not have gained
    /// bindings or tags; an in-place draft must not have gained
    /// a binding onto the appended page; the source must not
    /// have been re-created meanwhile.
    pub fn undo_merge(
        &self,
        source: &UnitSnapshot,
        pre: &VersionRowSnap,
        post: &VersionRowSnap,
        rebinds: &MergeRebinds,
    ) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let cur_post = Self::version_snap_on(&tx, &post.id)?.ok_or(
            "并入生成的草稿已不存在，无法撤回并入".to_string(),
        )?;
        if !Self::version_snap_same(&cur_post, post) {
            return Err(
                "目标草稿在并入后又被修改，无法撤回并入；请先处理草稿的后续修改".into(),
            );
        }
        if pre.id == post.id {
            // In-place: bindings created after the merge that
            // address the appended page (slots at or beyond the
            // pre-merge page count) would dangle over a page the
            // restore removes.
            let dangling: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM page_bindings WHERE (from_version_id=?1 AND from_slot>=?2) OR (to_version_id=?1 AND to_slot>=?2)",
                    params![post.id, pre.page_count],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if dangling > 0 {
                return Err(
                    "草稿在并入后新增了指向被并入页的页面绑定，无法撤回并入".into(),
                );
            }
            let n = tx
                .execute(
                    "UPDATE versions SET fragment_hash=?2, page_count=?3, pages_json=?4, text_all=?5, scripts_json=?6 WHERE id=?1 AND status IN ('draft','working')",
                    params![
                        pre.id,
                        pre.fragment_hash,
                        pre.page_count,
                        pre.pages_json,
                        pre.text_all,
                        pre.scripts_json
                    ],
                )
                .map_err(db_err)?;
            if n == 0 {
                return Err("目标草稿状态已变化，无法撤回并入".into());
            }
        } else {
            let cur_pre = Self::version_snap_on(&tx, &pre.id)?
                .ok_or("目标内容块的工作版本已不存在，无法撤回并入".to_string())?;
            if !Self::version_snap_same(&cur_pre, pre) {
                return Err("目标内容块的工作版本在并入后已变化，无法撤回并入".into());
            }
            let refs: i64 = tx
                .query_row(
                    "SELECT (SELECT COUNT(*) FROM page_bindings WHERE from_version_id=?1 OR to_version_id=?1) + (SELECT COUNT(*) FROM version_tags WHERE version_id=?1)",
                    params![post.id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if refs > 0 {
                return Err(
                    "并入生成的草稿已被引用（页面绑定或标签），无法撤回并入".into(),
                );
            }
            tx.execute("DELETE FROM versions WHERE id=?1", params![post.id])
                .map_err(db_err)?;
        }
        // Resurrect the source: every id it owned must still be
        // free — a collision means the world rebuilt something
        // under the same identity, and overwriting it would be
        // worse than refusing.
        if Self::object_exists_on(&tx, "unit", &source.unit.id)? {
            return Err("源内容块已重新存在，无法撤回并入".into());
        }
        for v in &source.versions {
            if Self::object_exists_on(&tx, "version", &v.id)? {
                return Err("源内容块的版本已重新存在，无法撤回并入".into());
            }
        }
        Self::insert_unit_snapshot(&tx, source)?;
        // The merge's reference re-anchors roll back inside
        // the same transaction (the dual-route discipline):
        // each provisionally re-anchored entry returns to the
        // source version it named, mark and all, under the
        // guard that nothing has touched it since the merge.
        let rebind_branches = Self::rebinds_apply_on(&tx, rebinds, false)?;
        tx.commit().map_err(db_err)?;
        for (index_id, branch) in &rebind_branches {
            let _ = self.refresh_branch_seq(index_id, branch);
        }
        Ok(())
    }

    fn version_line_snap_on(
        conn: &Connection,
        id: &str,
    ) -> SResult<Option<VersionLineSnap>> {
        conn.query_row(
            &format!(
                "SELECT {}, line_pos FROM versions WHERE id=?1",
                Self::VERSION_SNAP_COLS
            ),
            params![id],
            |r| {
                Ok(VersionLineSnap {
                    row: Self::row_to_version_snap(r)?,
                    line_pos: r.get(16)?,
                })
            },
        )
        .optional()
        .map_err(db_err)
    }

    /// Line-snapshot equality: the row payload comparison
    /// (`version_snap_same`) PLUS the two things an insertion
    /// into the line writes — the number itself and the
    /// display position. `version_snap_same` alone treats the
    /// number as provenance; here the number is the payload
    /// being restored, so a later renumber or reorder must
    /// refuse the undo rather than be stomped by it.
    fn line_snap_same(a: &VersionLineSnap, b: &VersionLineSnap) -> bool {
        Self::version_snap_same(&a.row, &b.row)
            && a.row.semver == b.row.semver
            && a.line_pos == b.line_pos
    }

    /// Every row of one rendition line, verbatim, with its
    /// display position (the seam-insert undo's capture):
    /// read raw like `snapshot_unit`'s version read — a
    /// trashed row rides along, so a restore/purge of any
    /// row of the line after the insert refuses the undo
    /// instead of half-landing.
    pub fn snapshot_version_line(
        &self,
        rendition_id: &str,
    ) -> SResult<Vec<VersionLineSnap>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {}, line_pos FROM versions WHERE rendition_id=?1 ORDER BY created_ms, rowid",
                Self::VERSION_SNAP_COLS
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![rendition_id], |r| {
                Ok(VersionLineSnap {
                    row: Self::row_to_version_snap(r)?,
                    line_pos: r.get(16)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Write `target`'s numbers and display positions over
    /// the line's rows (the shared restore half of the
    /// seam-insert undo/redo): rows whose number changes are
    /// parked on temporary high numbers first — the insert
    /// cascade's own two-phase discipline, so the unique
    /// index never sees a collision mid-restore — and each
    /// landed number change leaves a renumber record under
    /// `reason`. Position-only changes leave no record
    /// (positions have no ledger).
    fn restore_line_numbers(
        tx: &Connection,
        target: &[VersionLineSnap],
        current: &[VersionLineSnap],
        author: &str,
        reason: &str,
    ) -> SResult<()> {
        let changed: Vec<&VersionLineSnap> = target
            .iter()
            .filter(|t| {
                current
                    .iter()
                    .find(|c| c.row.id == t.row.id)
                    .is_some_and(|c| c.row.semver != t.row.semver)
            })
            .collect();
        for (idx, t) in changed.iter().enumerate() {
            let from = current
                .iter()
                .find(|c| c.row.id == t.row.id)
                .ok_or_else(|| "版本线快照不完整".to_string())?;
            let tmp_major = from.row.major + 1_000_000 + idx as i64;
            tx.execute(
                "UPDATE versions SET semver=?2, major=?3 WHERE id=?1",
                params![
                    t.row.id,
                    format!("{tmp_major}.{}.{}", from.row.minor, from.row.patch),
                    tmp_major
                ],
            )
            .map_err(db_err)?;
        }
        for t in target {
            tx.execute(
                "UPDATE versions SET line_pos=?2 WHERE id=?1",
                params![t.row.id, t.line_pos],
            )
            .map_err(db_err)?;
        }
        let at = now_ms();
        for t in &changed {
            let from = current
                .iter()
                .find(|c| c.row.id == t.row.id)
                .ok_or_else(|| "版本线快照不完整".to_string())?;
            tx.execute(
                "UPDATE versions SET semver=?2, major=?3, minor=?4, patch=?5 WHERE id=?1",
                params![t.row.id, t.row.semver, t.row.major, t.row.minor, t.row.patch],
            )
            .map_err(db_err)?;
            tx.execute(
                "INSERT INTO version_renumbers(id, version_id, from_semver, to_semver, reason, by, at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    new_id("rnm"),
                    t.row.id,
                    from.row.semver,
                    t.row.semver,
                    reason,
                    author,
                    at
                ],
            )
            .map_err(db_err)?;
        }
        Ok(())
    }

    /// Undo a seam-born version insert
    /// (`insert_version_at_seam`): the created row leaves and
    /// every shifted row takes its pre-insert number and
    /// position back, as ONE step. `pre` / `post` are the
    /// whole-line snapshots from before / after the insert
    /// (`post` includes the created row). Guards, all before
    /// any write (the undo_merge discipline): the created row
    /// must still be exactly its birth image and must not
    /// have gained a binding or a tag; every other row must
    /// still equal its post-insert image — a line that moved
    /// on (an edit, a renumber, a reorder, a restore) refuses
    /// rather than being stomped.
    pub fn undo_insert_version_at(
        &self,
        created_id: &str,
        pre: &[VersionLineSnap],
        post: &[VersionLineSnap],
        author: &str,
    ) -> SResult<()> {
        let created = post
            .iter()
            .find(|s| s.row.id == created_id)
            .ok_or_else(|| "撤销数据不完整：缺少新建版本的记录".to_string())?;
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let cur_created = Self::version_line_snap_on(&tx, created_id)?
            .ok_or_else(|| "缝位新建的版本已不存在，无法撤回".to_string())?;
        if !Self::line_snap_same(&cur_created, created) {
            return Err("缝位新建的版本在粘贴后又被修改，无法撤回".into());
        }
        let refs: i64 = tx
            .query_row(
                "SELECT (SELECT COUNT(*) FROM page_bindings WHERE from_version_id=?1 OR to_version_id=?1) + (SELECT COUNT(*) FROM version_tags WHERE version_id=?1)",
                params![created_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if refs > 0 {
            return Err("缝位新建的版本已被引用（页面绑定或标签），无法撤回".into());
        }
        for snap in post {
            if snap.row.id == created_id {
                continue;
            }
            let cur = Self::version_line_snap_on(&tx, &snap.row.id)?
                .ok_or_else(|| "版本线在粘贴后已变化，无法撤回".to_string())?;
            if !Self::line_snap_same(&cur, snap) {
                return Err("版本线在粘贴后已变化，无法撤回".into());
            }
        }
        // The created row leaves first: at a tail seam it
        // holds the very number the restore hands back to
        // the oldest row.
        tx.execute("DELETE FROM versions WHERE id=?1", params![created_id])
            .map_err(db_err)?;
        Self::restore_line_numbers(&tx, pre, post, author, "撤销缝位新建版本，编号回退")?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Redo a seam-born version insert: the line must still
    /// stand exactly at its pre-insert image; the shifted
    /// rows take their post-insert numbers back and the
    /// created row is re-inserted verbatim (identity,
    /// content and position — the resurrection rule for its
    /// publish stamp: created_ms for published states).
    pub fn redo_insert_version_at(
        &self,
        created_id: &str,
        pre: &[VersionLineSnap],
        post: &[VersionLineSnap],
        author: &str,
    ) -> SResult<()> {
        let created = post
            .iter()
            .find(|s| s.row.id == created_id)
            .ok_or_else(|| "重做数据不完整：缺少新建版本的记录".to_string())?;
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        if Self::version_line_snap_on(&tx, created_id)?.is_some() {
            return Err("缝位新建的版本已重新存在，无法重做".into());
        }
        for snap in pre {
            let cur = Self::version_line_snap_on(&tx, &snap.row.id)?
                .ok_or_else(|| "版本线在撤回后已变化，无法重做".to_string())?;
            if !Self::line_snap_same(&cur, snap) {
                return Err("版本线在撤回后已变化，无法重做".into());
            }
        }
        let post_rows: Vec<VersionLineSnap> = post
            .iter()
            .filter(|s| s.row.id != created_id)
            .cloned()
            .collect();
        Self::restore_line_numbers(
            &tx,
            &post_rows,
            pre,
            author,
            "重做缝位新建版本，编号顺移",
        )?;
        let v = &created.row;
        tx.execute(
            "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, line_pos, published_ms, lang) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
            params![
                v.id,
                v.rendition_id,
                v.semver,
                v.major,
                v.minor,
                v.patch,
                v.basis_revision,
                v.author,
                v.note,
                v.created_ms,
                v.fragment_hash,
                v.page_count,
                v.pages_json,
                v.text_all,
                v.status,
                v.scripts_json,
                created.line_pos,
                if v.status == "normal" || v.status == "recalled" {
                    v.created_ms
                } else {
                    0
                },
                // The row's own language stamp, restored
                // verbatim from the snapshot.
                v.lang.clone()
            ],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Whether the unit `snap` was taken of still matches the
    /// snapshot on every field a dissolve would destroy (redo
    /// support): the unit row's columns, the rendition set, each
    /// version's mutable payload (the `version_snap_same`
    /// basis), and the tag / binding / attachment / trash-row
    /// identity sets. A hand edit that only rewrites a tag's
    /// value in place (same id, same count) is below this
    /// comparison's resolution — declared; every edit path the
    /// client exposes replaces rows or changes a version
    /// payload, both of which register.
    pub fn unit_snapshot_intact(&self, snap: &UnitSnapshot) -> SResult<bool> {
        let cur = match self.snapshot_unit(&snap.unit.id) {
            Ok(c) => c,
            Err(_) => return Ok(false),
        };
        let a = &snap.unit;
        let b = &cur.unit;
        if a.name != b.name
            || a.folder_id != b.folder_id
            || a.group_id != b.group_id
            || a.maintainer != b.maintainer
            || a.lead_lang != b.lead_lang
            || a.description != b.description
            || a.current_revision != b.current_revision
            || a.created_ms != b.created_ms
            || a.sort != b.sort
        {
            return Ok(false);
        }
        if cur.renditions.len() != snap.renditions.len()
            || snap.renditions.iter().any(|r| {
                !cur.renditions
                    .iter()
                    .any(|c| c.id == r.id && c.form == r.form && c.lang == r.lang)
            })
        {
            return Ok(false);
        }
        if cur.versions.len() != snap.versions.len()
            || snap.versions.iter().any(|v| {
                !cur.versions
                    .iter()
                    .any(|c| c.id == v.id && Self::version_snap_same(c, v))
            })
        {
            return Ok(false);
        }
        let ids_same = |a: &[String], b: &[String]| {
            a.len() == b.len() && a.iter().all(|x| b.contains(x))
        };
        if !ids_same(
            &snap.version_tags.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
            &cur.version_tags.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
        ) || !ids_same(
            &snap.bindings.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
            &cur.bindings.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
        ) || !ids_same(
            &snap.attachments.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
            &cur.attachments.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
        ) || !ids_same(
            &snap.trash_rows.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
            &cur.trash_rows.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
        ) {
            return Ok(false);
        }
        Ok(true)
    }

    /// Redo a `merge_unit_page_into` that `undo_merge` reversed
    /// (Ctrl+Y): write the merge's product back — the target
    /// draft row returns to its `post` image (in place when the
    /// merge extended a draft, re-inserted verbatim when the
    /// merge seeded it) — and dissolve the source unit again.
    /// Guards, all before any write: the target must still sit
    /// at its `pre` image (a draft edited after the undo
    /// refuses — re-applying would silently discard that edit);
    /// a seeded draft's id must still be free, and no other
    /// working draft may have been born over the line meanwhile;
    /// the resurrected
    /// source must still match its snapshot (an edit to it
    /// after the undo refuses — dissolving would destroy it);
    /// and the publish-pin guard the forward merge carries is
    /// re-checked, since a version could have been pinned while
    /// the source lived again.
    pub fn redo_merge(
        &self,
        source: &UnitSnapshot,
        pre: &VersionRowSnap,
        post: &VersionRowSnap,
        rebinds: &MergeRebinds,
    ) -> SResult<()> {
        if pre.id == post.id {
            let cur = Self::version_snap_on(&self.conn, &pre.id)?
                .ok_or("目标草稿已不存在，无法重做并入".to_string())?;
            if !Self::version_snap_same(&cur, pre) {
                return Err(
                    "目标草稿在撤回并入后又被修改，无法重做并入；请先处理草稿的后续修改"
                        .into(),
                );
            }
        } else {
            let cur_pre = Self::version_snap_on(&self.conn, &pre.id)?
                .ok_or("目标内容块的工作版本已不存在，无法重做并入".to_string())?;
            if !Self::version_snap_same(&cur_pre, pre) {
                return Err(
                    "目标内容块的工作版本在撤回并入后已变化，无法重做并入".into(),
                );
            }
            if Self::version_snap_on(&self.conn, &post.id)?.is_some() {
                return Err("并入生成的草稿已重新存在，无法重做并入".into());
            }
            // A re-inserted seeded draft must still be the
            // rendition's only working row: a working draft born
            // meanwhile (an unrelated edit seeded one) would
            // leave two working surfaces over the line. (The
            // post id is known free here, so any working row
            // found is necessarily a different one.)
            if post.status == "working"
                && self.working_version(&post.rendition_id)?.is_some()
            {
                return Err("目标内容块已另有未定号草稿，无法重做并入".into());
            }
        }
        if !Self::object_exists_on(&self.conn, "unit", &source.unit.id)? {
            return Err("源内容块已不存在，无法重做并入".into());
        }
        if !self.unit_snapshot_intact(source)? {
            return Err(
                "源内容块在撤回并入后已被修改，无法重做并入；重做会丢失这些修改".into(),
            );
        }
        let pinned_live: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id JOIN versions v ON v.id = p.version_id JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = ?1 AND s.state = 'live'",
                params![source.unit.id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if pinned_live > 0 {
            return Err(
                "该内容块的版本正被演示厅条目钉为正式版，不能重做并入；请先更新该条目的演示推送或将其下架"
                    .into(),
            );
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        if pre.id == post.id {
            let n = tx
                .execute(
                    "UPDATE versions SET fragment_hash=?2, page_count=?3, pages_json=?4, text_all=?5, scripts_json=?6 WHERE id=?1 AND status IN ('draft','working')",
                    params![
                        post.id,
                        post.fragment_hash,
                        post.page_count,
                        post.pages_json,
                        post.text_all,
                        post.scripts_json
                    ],
                )
                .map_err(db_err)?;
            if n == 0 {
                return Err("目标草稿状态已变化，无法重做并入".into());
            }
        } else {
            tx.execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, published_ms, lang) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
                params![
                    post.id,
                    post.rendition_id,
                    post.semver,
                    post.major,
                    post.minor,
                    post.patch,
                    post.basis_revision,
                    post.author,
                    post.note,
                    post.created_ms,
                    post.fragment_hash,
                    post.page_count,
                    post.pages_json,
                    post.text_all,
                    post.status,
                    post.scripts_json,
                    // Same resurrection rule as
                    // insert_unit_snapshot (in practice this
                    // row is the merge-seeded draft: stamp 0).
                    if post.status == "normal" || post.status == "recalled" {
                        post.created_ms
                    } else {
                        0
                    },
                    // The row's own language stamp, restored
                    // verbatim from the snapshot.
                    post.lang.clone()
                ],
            )
            .map_err(db_err)?;
        }
        // The reference re-anchors re-apply while the
        // landing draft stands restored and before the
        // source dissolves again (their guards run inside
        // this transaction).
        let rebind_branches = Self::rebinds_apply_on(&tx, rebinds, true)?;
        Self::delete_unit_rows(&tx, &source.unit.id)?;
        tx.commit().map_err(db_err)?;
        for (index_id, branch) in &rebind_branches {
            let _ = self.refresh_branch_seq(index_id, branch);
        }
        Ok(())
    }

    /// Undo a `merge_unit_into_new_draft`: delete the
    /// numbered drafts the merge borned in the target (one
    /// per source language line since the 2026-12-03
    /// option-A widening) and resurrect the dissolved
    /// source unit from its snapshot. The target's own
    /// versions were never touched, so there is no target
    /// row to restore — `created` is the undo's whole
    /// guard image: EVERY created row must still equal
    /// its snapshot (a draft edited after the merge
    /// refuses — deleting it would silently discard that
    /// edit) and none may have gained bindings or tags;
    /// all rows are checked before any is deleted, inside
    /// the one transaction. The source resurrection is
    /// undo_merge's, verbatim — the snapshot names every
    /// rendition and version the source owned, working
    /// drafts included, so the whole unit comes back.
    pub fn undo_merge_new_draft(
        &self,
        source: &UnitSnapshot,
        created: &[VersionRowSnap],
        rebinds: &MergeRebinds,
    ) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for row in created {
            let cur = Self::version_snap_on(&tx, &row.id)?.ok_or(
                "并入生成的草稿已不存在，无法撤回并入".to_string(),
            )?;
            if !Self::version_snap_same(&cur, row) {
                return Err(
                    "并入生成的草稿在并入后又被修改，无法撤回并入；请先处理草稿的后续修改"
                        .into(),
                );
            }
            let refs: i64 = tx
                .query_row(
                    "SELECT (SELECT COUNT(*) FROM page_bindings WHERE from_version_id=?1 OR to_version_id=?1) + (SELECT COUNT(*) FROM version_tags WHERE version_id=?1)",
                    params![row.id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if refs > 0 {
                return Err(
                    "并入生成的草稿已被引用（页面绑定或标签），无法撤回并入".into(),
                );
            }
        }
        // The merge's reference re-anchors roll back before
        // the created drafts go (the dual-route discipline):
        // each provisionally re-anchored entry returns to
        // the source version it named, mark and all, under
        // the guard that nothing has touched it since.
        let rebind_branches = Self::rebinds_apply_on(&tx, rebinds, false)?;
        for row in created {
            tx.execute("DELETE FROM versions WHERE id=?1", params![row.id])
                .map_err(db_err)?;
        }
        // Resurrect the source: every id it owned must still
        // be free (undo_merge's rule, verbatim).
        if Self::object_exists_on(&tx, "unit", &source.unit.id)? {
            return Err("源内容块已重新存在，无法撤回并入".into());
        }
        for v in &source.versions {
            if Self::object_exists_on(&tx, "version", &v.id)? {
                return Err("源内容块的版本已重新存在，无法撤回并入".into());
            }
        }
        Self::insert_unit_snapshot(&tx, source)?;
        tx.commit().map_err(db_err)?;
        for (index_id, branch) in &rebind_branches {
            let _ = self.refresh_branch_seq(index_id, branch);
        }
        Ok(())
    }

    /// Redo a `merge_unit_into_new_draft` that
    /// `undo_merge_new_draft` reversed (Ctrl+Y): re-insert
    /// the created draft rows verbatim and dissolve the
    /// source unit again. Guards mirror redo_merge's:
    /// every created row's id must still be free; the
    /// resurrected source must still match its snapshot
    /// (an edit to it after the undo refuses — dissolving
    /// would destroy it); and the publish-pin guard the
    /// forward merge carries is re-checked, since a
    /// version could have been pinned while the source
    /// lived again.
    pub fn redo_merge_new_draft(
        &self,
        source: &UnitSnapshot,
        created: &[VersionRowSnap],
        rebinds: &MergeRebinds,
    ) -> SResult<()> {
        for row in created {
            if Self::version_snap_on(&self.conn, &row.id)?.is_some() {
                return Err("并入生成的草稿已重新存在，无法重做并入".into());
            }
        }
        if !Self::object_exists_on(&self.conn, "unit", &source.unit.id)? {
            return Err("源内容块已不存在，无法重做并入".into());
        }
        if !self.unit_snapshot_intact(source)? {
            return Err(
                "源内容块在撤回并入后已被修改，无法重做并入；重做会丢失这些修改"
                    .into(),
            );
        }
        let pinned_live: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id JOIN versions v ON v.id = p.version_id JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = ?1 AND s.state = 'live'",
                params![source.unit.id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if pinned_live > 0 {
            return Err(
                "该内容块的版本正被演示厅条目钉为正式版，不能重做并入；请先更新该条目的演示推送或将其下架"
                    .into(),
            );
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        // The rows return verbatim (redo_merge's re-insert,
        // same column set and the same published-stamp rule:
        // a draft's stamp is 0).
        for row in created {
            tx.execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, published_ms, lang) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
                params![
                    row.id,
                    row.rendition_id,
                    row.semver,
                    row.major,
                    row.minor,
                    row.patch,
                    row.basis_revision,
                    row.author,
                    row.note,
                    row.created_ms,
                    row.fragment_hash,
                    row.page_count,
                    row.pages_json,
                    row.text_all,
                    row.status,
                    row.scripts_json,
                    if row.status == "normal" || row.status == "recalled" {
                        row.created_ms
                    } else {
                        0
                    },
                    // The row's own language stamp, restored
                    // verbatim from the snapshot.
                    row.lang.clone()
                ],
            )
            .map_err(db_err)?;
        }
        // The reference re-anchors re-apply while the born
        // drafts stand restored and before the source
        // dissolves again (their guards run inside this
        // transaction).
        let rebind_branches = Self::rebinds_apply_on(&tx, rebinds, true)?;
        Self::delete_unit_rows(&tx, &source.unit.id)?;
        tx.commit().map_err(db_err)?;
        for (index_id, branch) in &rebind_branches {
            let _ = self.refresh_branch_seq(index_id, branch);
        }
        Ok(())
    }

    /// Undo a `merge_unit_dual_route` (the #30 card
    /// drag's composite merge, merge model of user
    /// ruling 2026-12-05): the merge MOVED the source's
    /// rows — it neither borned nor deleted them — so
    /// the undo moves them back. Every moved version
    /// returns to its pre-merge rendition with its
    /// pre-merge number and status; the source unit's
    /// row is resurrected (its versions still exist —
    /// only the unit row, its attachments and its
    /// trash-overlay rows went with the dissolve and are
    /// restored from the snapshot); re-homed renditions
    /// return to the source and dissolve-deleted ones
    /// are re-inserted; renditions the merge created
    /// drop once they stand empty; bindings the merge
    /// created are deleted and bindings it re-filed
    /// return to the source's filing; use-selections and
    /// mounts return to their before-images; and the
    /// entry migration rolls back through
    /// `rebinds_apply_on`. Guards (the snapshot
    /// discipline): every moved row must still equal its
    /// after-image (payload + status) AND still stand in
    /// the rendition the merge put it in — a row edited
    /// or moved on since the merge refuses the whole
    /// undo — and a live showroom pin on any moved row
    /// refuses likewise. (The old form's bindings/tags
    /// refusal is gone: a moved row legitimately carries
    /// the bindings and tags it already had before the
    /// merge.)
    pub fn undo_merge_dual_route(
        &self,
        source: &UnitSnapshot,
        created: &[VersionRowSnap],
        created_renditions: &[RenditionRec],
        rebinds: &MergeRebinds,
    ) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for row in created {
            let cur = Self::version_snap_on(&tx, &row.id)?
                .ok_or("并入移动的版本已不存在，无法撤回并入".to_string())?;
            if !Self::version_snap_same(&cur, row) || cur.rendition_id != row.rendition_id {
                return Err(
                    "并入移动的版本在并入后又被修改，无法撤回并入；请先处理其后续修改".into(),
                );
            }
            let pinned_live: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id WHERE p.version_id = ?1 AND s.state = 'live'",
                    params![row.id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if pinned_live > 0 {
                return Err(
                    "并入移动的版本正被演示厅条目钉为正式版，无法撤回并入；请先更新该条目的演示推送或将其下架"
                        .into(),
                );
            }
        }
        // The entry migration rolls back first: its
        // guards (branch heads still on the migration
        // commits, migrated entries untouched since) run
        // inside this transaction, so a refusal leaves
        // the whole undo unapplied.
        let rebind_branches = Self::rebinds_apply_on(&tx, rebinds, false)?;
        // Bindings the merge created go (guarded: the
        // pair must still stand as the merge left it).
        for b in &rebinds.created_bindings {
            let n = tx
                .execute(
                    "DELETE FROM page_bindings WHERE id=?1 AND from_version_id=?2 AND to_version_id=?3",
                    params![b.id, b.from_version_id, b.to_version_id],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err("并入新建的页面绑定已被修改，无法撤回并入".into());
            }
        }
        // Bindings the merge re-filed return to the
        // source's filing.
        for m in &rebinds.bindings_moved {
            let n = tx
                .execute(
                    "UPDATE page_bindings SET unit_id=?2 WHERE id=?1 AND unit_id=?3",
                    params![m.binding_id, m.from_unit_id, m.to_unit_id],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err("并入改归档的页面绑定已被改动，无法撤回并入".into());
            }
        }
        // Use-selections and mounts return to their
        // before-images.
        let moved_ids: HashSet<String> = created.iter().map(|v| v.id.clone()).collect();
        Self::split_restore_small_rows(
            &tx,
            &moved_ids,
            &rebinds.use_sel_before,
            &rebinds.mounts_before,
        )?;
        // Resurrect the source unit's row: every id it
        // owned must still be free (the versions were
        // never deleted — the check is the discipline's
        // own).
        if Self::object_exists_on(&tx, "unit", &source.unit.id)? {
            return Err("源内容块已重新存在，无法撤回并入".into());
        }
        let u = &source.unit;
        tx.execute(
            "INSERT INTO units(id, name, folder_id, group_id, maintainer, lead_lang, description, current_revision, created_ms, sort) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                u.id,
                u.name,
                u.folder_id,
                u.group_id,
                u.maintainer,
                u.lead_lang,
                u.description,
                u.current_revision,
                u.created_ms,
                u.sort
            ],
        )
        .map_err(db_err)?;
        // Renditions: re-homed ones flip back to the
        // source; ones the dissolve deleted are
        // re-inserted from the snapshot.
        for r in &source.renditions {
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM renditions WHERE id=?1)",
                    params![r.id],
                    |x| x.get(0),
                )
                .map_err(db_err)?;
            if exists {
                tx.execute(
                    "UPDATE renditions SET unit_id=?2 WHERE id=?1",
                    params![r.id, source.unit.id],
                )
                .map_err(db_err)?;
            } else {
                tx.execute(
                    "INSERT INTO renditions(id, unit_id, form, lang) VALUES(?1,?2,?3,?4)",
                    params![r.id, r.unit_id, r.form, r.lang],
                )
                .map_err(db_err)?;
            }
        }
        // Version rows return to their pre-merge homes,
        // numbers and statuses. The publish stamp follows
        // the resurrection rule in reverse: a row the
        // merge published (the direct bind) that was not
        // published before loses the stamp the merge gave
        // it.
        let after_by_id: std::collections::HashMap<&str, &VersionRowSnap> =
            created.iter().map(|v| (v.id.as_str(), v)).collect();
        for before in &source.versions {
            tx.execute(
                "UPDATE versions SET rendition_id=?2, semver=?3, major=?4, minor=?5, patch=?6, status=?7 WHERE id=?1",
                params![
                    before.id,
                    before.rendition_id,
                    before.semver,
                    before.major,
                    before.minor,
                    before.patch,
                    before.status
                ],
            )
            .map_err(db_err)?;
            if let Some(after) = after_by_id.get(before.id.as_str()) {
                if after.status == "normal"
                    && !matches!(before.status.as_str(), "normal" | "recalled")
                {
                    tx.execute(
                        "UPDATE versions SET published_ms=0 WHERE id=?1",
                        params![before.id],
                    )
                    .map_err(db_err)?;
                }
            }
        }
        // Attachments and trash-overlay rows the dissolve
        // took return from the snapshot.
        for a in &source.attachments {
            tx.execute(
                "INSERT INTO attachments(id, parent_type, parent_id, filename, hash, size, uploader, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    a.id,
                    a.parent_type,
                    a.parent_id,
                    a.filename,
                    a.hash,
                    a.size,
                    a.uploader,
                    a.created_ms
                ],
            )
            .map_err(db_err)?;
        }
        for t in &source.trash_rows {
            tx.execute(
                "INSERT OR IGNORE INTO trash_items(id, kind, object_id, title, origin, deleted_by, deleted_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    t.id, t.kind, t.object_id, t.title, t.origin, t.deleted_by, t.deleted_ms
                ],
            )
            .map_err(db_err)?;
        }
        // Renditions the merge created drop only once
        // they stand empty — one that gained other
        // versions since the merge keeps them, and its
        // row (the redo finds it again and reuses it).
        for rend in created_renditions {
            tx.execute(
                "DELETE FROM renditions WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM versions WHERE rendition_id=?1)",
                params![rend.id],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        // The rolled-back heads' sequence fingerprints
        // follow (best-effort bookkeeping, refreshed now
        // that the source stands resurrected and the
        // restored heads resolve against it).
        for (index_id, branch) in &rebind_branches {
            let _ = self.refresh_branch_seq(index_id, branch);
        }
        Ok(())
    }

    /// Redo a `merge_unit_dual_route` that
    /// `undo_merge_dual_route` reversed (Ctrl+Y):
    /// re-apply the move — created renditions return,
    /// re-homed renditions flip to the target, every
    /// moved version takes its after-image (home, number,
    /// status), small rows take their after-images,
    /// re-filed bindings flip forward, created bindings
    /// are re-inserted verbatim, the entry migration
    /// re-applies, and the source dissolves again.
    /// Guards mirror the undo's: the resurrected source
    /// must still match its snapshot (an edit after the
    /// undo refuses — dissolving would destroy it), each
    /// moved row must still stand at its before-image
    /// (home, number, status), and the publish-pin guard
    /// the forward merge carries is re-checked, since a
    /// version could have been pinned while the source
    /// lived again.
    pub fn redo_merge_dual_route(
        &self,
        source: &UnitSnapshot,
        created: &[VersionRowSnap],
        created_renditions: &[RenditionRec],
        rebinds: &MergeRebinds,
    ) -> SResult<()> {
        for rend in created_renditions {
            if let Ok(existing) = self.get_rendition(&rend.id) {
                if existing.unit_id != rend.unit_id
                    || existing.form != rend.form
                    || existing.lang != rend.lang
                {
                    return Err("并入生成的形态已重新存在且不一致，无法重做并入".into());
                }
            }
        }
        if !Self::object_exists_on(&self.conn, "unit", &source.unit.id)? {
            return Err("源内容块已不存在，无法重做并入".into());
        }
        if !self.unit_snapshot_intact(source)? {
            return Err("源内容块在撤回并入后已被修改，无法重做并入；重做会丢失这些修改".into());
        }
        for before in &source.versions {
            let cur = Self::version_snap_on(&self.conn, &before.id)?
                .ok_or("源内容块的版本已不存在，无法重做并入".to_string())?;
            if cur.rendition_id != before.rendition_id
                || cur.semver != before.semver
                || cur.status != before.status
            {
                return Err(
                    "源内容块的版本在撤回并入后已被移动或改号，无法重做并入".into(),
                );
            }
        }
        let pinned_live: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id JOIN versions v ON v.id = p.version_id JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id = ?1 AND s.state = 'live'",
                params![source.unit.id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if pinned_live > 0 {
            return Err(
                "该内容块的版本正被演示厅条目钉为正式版，不能重做并入；请先更新该条目的演示推送或将其下架"
                    .into(),
            );
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        // Created renditions return BEFORE the version
        // rows that live in them (one the undo left
        // standing is already there and is skipped by the
        // insert's own guard).
        for rend in created_renditions {
            tx.execute(
                "INSERT INTO renditions(id, unit_id, form, lang) SELECT ?1,?2,?3,?4 WHERE NOT EXISTS(SELECT 1 FROM renditions WHERE id=?1)",
                params![rend.id, rend.unit_id, rend.form, rend.lang],
            )
            .map_err(db_err)?;
        }
        // Re-homed renditions flip to the target again.
        for r in &rebinds.moved_renditions {
            let n = tx
                .execute(
                    "UPDATE renditions SET unit_id=?2 WHERE id=?1 AND unit_id=?3",
                    params![r.id, r.unit_id, source.unit.id],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err("并入移动的形态在撤回并入后已被改动，无法重做并入".into());
            }
        }
        // Version rows take their after-images; the
        // publish stamp follows the standing redo rule (a
        // row the merge published that was not published
        // before is stamped with its birth instant).
        let before_by_id: std::collections::HashMap<&str, &VersionRowSnap> =
            source.versions.iter().map(|v| (v.id.as_str(), v)).collect();
        for row in created {
            tx.execute(
                "UPDATE versions SET rendition_id=?2, semver=?3, major=?4, minor=?5, patch=?6, status=?7 WHERE id=?1",
                params![
                    row.id,
                    row.rendition_id,
                    row.semver,
                    row.major,
                    row.minor,
                    row.patch,
                    row.status
                ],
            )
            .map_err(db_err)?;
            if row.status == "normal" {
                if let Some(before) = before_by_id.get(row.id.as_str()) {
                    if !matches!(before.status.as_str(), "normal" | "recalled") {
                        tx.execute(
                            "UPDATE versions SET published_ms=?2 WHERE id=?1",
                            params![row.id, row.created_ms],
                        )
                        .map_err(db_err)?;
                    }
                }
            }
        }
        // Small rows take their after-images.
        let moved_ids: HashSet<String> = created.iter().map(|v| v.id.clone()).collect();
        Self::split_restore_small_rows(
            &tx,
            &moved_ids,
            &rebinds.use_sel_after,
            &rebinds.mounts_after,
        )?;
        // Re-filed bindings flip forward; created
        // bindings are re-inserted verbatim.
        for m in &rebinds.bindings_moved {
            let n = tx
                .execute(
                    "UPDATE page_bindings SET unit_id=?2 WHERE id=?1 AND unit_id=?3",
                    params![m.binding_id, m.to_unit_id, m.from_unit_id],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err("并入改归档的页面绑定已被改动，无法重做并入".into());
            }
        }
        for b in &rebinds.created_bindings {
            tx.execute(
                "INSERT INTO page_bindings(id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                params![
                    b.id,
                    b.unit_id,
                    b.from_version_id,
                    b.from_slot,
                    b.to_version_id,
                    b.to_slot,
                    b.kind,
                    b.author,
                    b.created_ms,
                    b.from_page_id,
                    b.to_page_id,
                    b.lang,
                    b.sort
                ],
            )
            .map_err(db_err)?;
        }
        // The entry migration re-applies while the moved
        // rows stand restored and before the source
        // dissolves again (its guards run inside this
        // transaction: a refusal leaves the whole redo
        // unapplied).
        let rebind_branches = Self::rebinds_apply_on(&tx, rebinds, true)?;
        Self::delete_unit_rows(&tx, &source.unit.id)?;
        tx.commit().map_err(db_err)?;
        for (index_id, branch) in &rebind_branches {
            let _ = self.refresh_branch_seq(index_id, branch);
        }
        Ok(())
    }

    /// Apply one direction of a dual-route merge's
    /// reference rebinds on a caller-provided connection
    /// (the undo / redo transaction): `forward = false`
    /// rolls each migration back to its pre-merge target,
    /// `forward = true` re-points each reference at the
    /// surviving module's born row. Every guard is the
    /// snapshot discipline the version rows follow —
    /// the world must still equal the image the direction
    /// expects (a branch head still on the commit the
    /// direction starts from, a migrated assembly entry
    /// or showroom pin untouched since), else the whole
    /// gesture refuses and the caller's transaction rolls
    /// back. Returns the (index, branch) pairs whose
    /// heads moved, for the caller's post-commit sequence
    /// fingerprint refresh.
    fn rebinds_apply_on(
        conn: &Connection,
        rebinds: &MergeRebinds,
        forward: bool,
    ) -> SResult<Vec<(String, String)>> {
        let mut branches: Vec<(String, String)> = Vec::new();
        // Index branch heads: records sharing an (index,
        // branch) share the migration commit — group them
        // so each head is checked and moved once.
        let mut groups: Vec<(&IndexEntryRebind, Vec<&IndexEntryRebind>)> = Vec::new();
        for rec in &rebinds.index_entries {
            match groups
                .iter_mut()
                .find(|(head, _)| head.index_id == rec.index_id && head.branch == rec.branch)
            {
                Some((_, members)) => members.push(rec),
                None => groups.push((rec, vec![rec])),
            }
        }
        for (head_rec, _) in &groups {
            let (want_head, set_head) = if forward {
                (head_rec.old_head.as_str(), head_rec.new_commit.as_str())
            } else {
                (head_rec.new_commit.as_str(), head_rec.old_head.as_str())
            };
            let cur: Option<String> = conn
                .query_row(
                    "SELECT head_commit FROM index_branches WHERE index_id=?1 AND name=?2",
                    params![head_rec.index_id, head_rec.branch],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_err)?
                .flatten();
            if cur.as_deref() != Some(want_head) {
                return Err(if forward {
                    "索引在撤回并入后又有修改，无法重做并入".into()
                } else {
                    "索引在并入后又有修改，无法撤回并入".into()
                });
            }
            conn.execute(
                "UPDATE index_branches SET head_commit=?3 WHERE index_id=?1 AND name=?2",
                params![head_rec.index_id, head_rec.branch, set_head],
            )
            .map_err(db_err)?;
            branches.push((head_rec.index_id.clone(), head_rec.branch.clone()));
        }
        // Saved assemblies: the migrated positions must
        // still hold the entries the direction starts
        // from; they are rewritten in place.
        let mut asm_groups: Vec<(&AssemblyEntryRebind, Vec<&AssemblyEntryRebind>)> = Vec::new();
        for rec in &rebinds.assembly_entries {
            match asm_groups
                .iter_mut()
                .find(|(head, _)| head.assembly_id == rec.assembly_id)
            {
                Some((_, members)) => members.push(rec),
                None => asm_groups.push((rec, vec![rec])),
            }
        }
        for (head_rec, members) in &asm_groups {
            let json: String = conn
                .query_row(
                    "SELECT entries_json FROM assemblies WHERE id=?1",
                    params![head_rec.assembly_id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            let mut entries: Vec<IndexEntry> =
                serde_json::from_str(&json).unwrap_or_default();
            for rec in members {
                let (want, set) = if forward {
                    (&rec.old_entry, &rec.new_entry)
                } else {
                    (&rec.new_entry, &rec.old_entry)
                };
                match entries.get(rec.position) {
                    Some(cur) if cur == want => {
                        entries[rec.position] = set.clone();
                    }
                    _ => {
                        return Err(if forward {
                            "组装条目在撤回并入后又有修改，无法重做并入".into()
                        } else {
                            "组装条目在并入后又有修改，无法撤回并入".into()
                        });
                    }
                }
            }
            conn.execute(
                "UPDATE assemblies SET entries_json=?2 WHERE id=?1",
                params![
                    head_rec.assembly_id,
                    serde_json::to_string(&entries).unwrap_or_default()
                ],
            )
            .map_err(db_err)?;
        }
        // Showroom pins: the row must still name the
        // version the direction starts from.
        for rec in &rebinds.showroom_pins {
            let (want, set) = if forward {
                (rec.old_version_id.as_str(), rec.new_version_id.as_str())
            } else {
                (rec.new_version_id.as_str(), rec.old_version_id.as_str())
            };
            let n = conn
                .execute(
                    "UPDATE showroom_pins SET version_id=?3 \
                     WHERE showroom_id=?1 AND pos=?2 AND version_id=?4",
                    params![rec.showroom_id, rec.pos, set, want],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err(if forward {
                    "演示钉版在撤回并入后又有修改，无法重做并入".into()
                } else {
                    "演示钉版在并入后又有修改，无法撤回并入".into()
                });
            }
        }
        Ok(branches)
    }

    // ---------- language-line split-out undo / redo ----------
    //
    // The split (`split_out_language_line`, store_notify)
    // moves a whole language line into a newborn module;
    // these two are its composite undo / redo, under the
    // dual-route merge undo's guard discipline: every
    // recorded after image must still match the live row,
    // or the operation refuses rather than rolling back
    // over newer work.

    /// The `version_use_sel` rows naming any of
    /// `version_ids`, in stored order — the capture both
    /// the split and its undo / redo compare and restore.
    fn use_sel_rows_on(
        conn: &Connection,
        version_ids: &HashSet<String>,
    ) -> SResult<Vec<UseSelSnap>> {
        let mut stmt = conn
            .prepare(
                "SELECT unit_id, rendition_id, version_id FROM version_use_sel ORDER BY rowid",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(UseSelSnap {
                    unit_id: r.get(0)?,
                    rendition_id: r.get(1)?,
                    version_id: r.get(2)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .filter(|r| version_ids.contains(&r.version_id))
            .collect())
    }

    pub(crate) fn use_sel_rows_for_versions(
        &self,
        version_ids: &HashSet<String>,
    ) -> SResult<Vec<UseSelSnap>> {
        Self::use_sel_rows_on(&self.conn, version_ids)
    }

    /// The `version_lang_mounts` rows naming any of
    /// `version_ids`, in stored order.
    fn lang_mount_rows_on(
        conn: &Connection,
        version_ids: &HashSet<String>,
    ) -> SResult<Vec<LangMountSnap>> {
        let mut stmt = conn
            .prepare(
                "SELECT unit_id, version_id, lang, state, updated_ms FROM version_lang_mounts ORDER BY rowid",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(LangMountSnap {
                    unit_id: r.get(0)?,
                    version_id: r.get(1)?,
                    lang: r.get(2)?,
                    state: r.get(3)?,
                    updated_ms: r.get(4)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .filter(|r| version_ids.contains(&r.version_id))
            .collect())
    }

    pub(crate) fn lang_mount_rows_for_versions(
        &self,
        version_ids: &HashSet<String>,
    ) -> SResult<Vec<LangMountSnap>> {
        Self::lang_mount_rows_on(&self.conn, version_ids)
    }

    fn use_sel_sets_same(a: &[UseSelSnap], b: &[UseSelSnap]) -> bool {
        let mut a: Vec<UseSelSnap> = a.to_vec();
        let mut b: Vec<UseSelSnap> = b.to_vec();
        let key = |r: &UseSelSnap| {
            (
                r.unit_id.clone(),
                r.rendition_id.clone(),
                r.version_id.clone(),
            )
        };
        a.sort_by_key(|r| key(r));
        b.sort_by_key(|r| key(r));
        a == b
    }

    fn lang_mount_sets_same(a: &[LangMountSnap], b: &[LangMountSnap]) -> bool {
        let mut a: Vec<LangMountSnap> = a.to_vec();
        let mut b: Vec<LangMountSnap> = b.to_vec();
        let key = |r: &LangMountSnap| {
            (
                r.unit_id.clone(),
                r.version_id.clone(),
                r.lang.clone(),
                r.state.clone(),
                r.updated_ms,
            )
        };
        a.sort_by_key(|r| key(r));
        b.sort_by_key(|r| key(r));
        a == b
    }

    fn unit_rec_same(a: &UnitRec, b: &UnitRec) -> bool {
        a.id == b.id
            && a.name == b.name
            && a.folder_id == b.folder_id
            && a.group_id == b.group_id
            && a.maintainer == b.maintainer
            && a.lead_lang == b.lead_lang
            && a.description == b.description
            && a.current_revision == b.current_revision
            && a.created_ms == b.created_ms
            && a.sort == b.sort
    }

    /// Replace the use_sel / mount rows naming the moved
    /// versions with the given image (undo passes the
    /// before image, redo the after image). The caller has
    /// already verified the live rows equal the opposite
    /// image, so the delete + insert is an exact swap.
    fn split_restore_small_rows(
        tx: &Connection,
        moving_ids: &HashSet<String>,
        use_sel: &[UseSelSnap],
        mounts: &[LangMountSnap],
    ) -> SResult<()> {
        for vid in moving_ids {
            tx.execute(
                "DELETE FROM version_use_sel WHERE version_id=?1",
                params![vid.as_str()],
            )
            .map_err(db_err)?;
            tx.execute(
                "DELETE FROM version_lang_mounts WHERE version_id=?1",
                params![vid.as_str()],
            )
            .map_err(db_err)?;
        }
        for row in use_sel {
            tx.execute(
                "INSERT INTO version_use_sel(unit_id, rendition_id, version_id) VALUES(?1,?2,?3)",
                params![row.unit_id, row.rendition_id, row.version_id],
            )
            .map_err(db_err)?;
        }
        for row in mounts {
            tx.execute(
                "INSERT INTO version_lang_mounts(unit_id, version_id, lang, state, updated_ms) VALUES(?1,?2,?3,?4,?5)",
                params![row.unit_id, row.version_id, row.lang, row.state, row.updated_ms],
            )
            .map_err(db_err)?;
        }
        Ok(())
    }

    /// Restore (undo) or re-apply (redo) the recorded
    /// entry rows of one entries table: each live string
    /// must still equal the image it is leaving (`expect`)
    /// and is replaced by the other image (`write`). The
    /// guarded update makes a drifted row fail the whole
    /// operation instead of being overwritten.
    fn split_swap_entry_rows(
        tx: &Connection,
        table: &str,
        snaps: &[IndexEntriesSnap],
        undo: bool,
    ) -> SResult<()> {
        for snap in snaps {
            let (expect, write) = if undo {
                (&snap.after, &snap.before)
            } else {
                (&snap.before, &snap.after)
            };
            let n = tx
                .execute(
                    &format!(
                        "UPDATE {table} SET entries_json=?3 WHERE id=?1 AND entries_json=?2"
                    ),
                    params![snap.commit_id, expect, write],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err(
                    "拆出涉及的索引条目已被后续修改，无法撤回或重做拆出；请先处理其后续修改"
                        .into(),
                );
            }
        }
        Ok(())
    }

    /// Undo one language-line split-out (Ctrl+Z): the new
    /// module dissolves and every moved version, record
    /// and reference returns to the source module, exactly
    /// as the split found them. Guards (the dual-route
    /// discipline): the new module's row must still equal
    /// the recorded birth row; it must hold nothing the
    /// split did not put there (no extra versions,
    /// renditions, attachments, or a trash row); every
    /// moved version must still equal its after image;
    /// and every re-pointed small record and entry row
    /// must still equal its after image.
    pub fn undo_split_out_language_line(
        &self,
        record: &SplitOutRecord,
    ) -> SResult<()> {
        let new_id = record.new_unit.id.as_str();
        let moving_ids: HashSet<String> = record
            .moved_versions
            .iter()
            .map(|m| m.after.id.clone())
            .collect();
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let cur_unit = self.get_unit(new_id).map_err(|_| {
            "拆出的模块已不存在，无法撤回拆出".to_string()
        })?;
        if !Self::unit_rec_same(&cur_unit, &record.new_unit) {
            return Err(
                "拆出的模块在拆出后又被修改，无法撤回拆出；请先处理其后续修改".into(),
            );
        }
        // Nothing new may have landed in the new module.
        let mut known_rends: HashSet<String> = HashSet::new();
        for r in record
            .created_renditions
            .iter()
            .chain(record.rehomed_renditions.iter())
        {
            known_rends.insert(r.id.clone());
        }
        let mut stmt = tx
            .prepare("SELECT id FROM renditions WHERE unit_id=?1")
            .map_err(db_err)?;
        let rend_ids = stmt
            .query_map(params![new_id], |r| r.get::<_, String>(0))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        drop(stmt);
        for rid in &rend_ids {
            if !known_rends.contains(rid) {
                return Err(
                    "拆出的模块在拆出后新增了版本形态，无法撤回拆出；请先处理其后续修改"
                        .into(),
                );
            }
        }
        let mut stmt = tx
            .prepare(
                "SELECT v.id FROM versions v JOIN renditions r ON r.id = v.rendition_id WHERE r.unit_id=?1",
            )
            .map_err(db_err)?;
        let ver_ids = stmt
            .query_map(params![new_id], |r| r.get::<_, String>(0))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        drop(stmt);
        for vid in &ver_ids {
            if !moving_ids.contains(vid) {
                return Err(
                    "拆出的模块在拆出后新增了版本，无法撤回拆出；请先处理其后续修改"
                        .into(),
                );
            }
        }
        let extras: i64 = tx
            .query_row(
                "SELECT (SELECT COUNT(*) FROM attachments WHERE parent_type='unit' AND parent_id=?1) + (SELECT COUNT(*) FROM trash_items WHERE kind='unit' AND object_id=?1)",
                params![new_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if extras > 0 {
            return Err(
                "拆出的模块在拆出后已被使用（附件或回收站记录），无法撤回拆出；请先处理其后续修改"
                    .into(),
            );
        }
        // Every moved version must still equal its after
        // image.
        for mv in &record.moved_versions {
            let cur = Self::version_snap_on(&tx, &mv.after.id)?
                .ok_or("拆出的版本已不存在，无法撤回拆出".to_string())?;
            if !Self::version_snap_same(&cur, &mv.after) {
                return Err(
                    "拆出的版本在拆出后又被修改，无法撤回拆出；请先处理其后续修改"
                        .into(),
                );
            }
        }
        // The re-pointed small records must still equal
        // their after images.
        if !Self::use_sel_sets_same(
            &Self::use_sel_rows_on(&tx, &moving_ids)?,
            &record.use_sel_after,
        ) || !Self::lang_mount_sets_same(
            &Self::lang_mount_rows_on(&tx, &moving_ids)?,
            &record.mounts_after,
        ) {
            return Err(
                "拆出的版本记录在拆出后又被修改，无法撤回拆出；请先处理其后续修改"
                    .into(),
            );
        }
        for mv in &record.bindings_moved {
            let cur: Option<String> = tx
                .query_row(
                    "SELECT unit_id FROM page_bindings WHERE id=?1",
                    params![mv.binding_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_err)?;
            if cur.as_deref() != Some(mv.to_unit_id.as_str()) {
                return Err(
                    "拆出涉及的页面绑定在拆出后又被修改，无法撤回拆出；请先处理其后续修改"
                        .into(),
                );
            }
        }
        // --- restore, references first ---
        Self::split_swap_entry_rows(&tx, "index_commits", &record.entries, true)?;
        Self::split_swap_entry_rows(&tx, "assemblies", &record.assemblies, true)?;
        for mv in &record.bindings_moved {
            tx.execute(
                "UPDATE page_bindings SET unit_id=?2 WHERE id=?1",
                params![mv.binding_id, mv.from_unit_id],
            )
            .map_err(db_err)?;
        }
        Self::split_restore_small_rows(
            &tx,
            &moving_ids,
            &record.use_sel_before,
            &record.mounts_before,
        )?;
        for mv in &record.moved_versions {
            if mv.before.rendition_id != mv.after.rendition_id {
                tx.execute(
                    "UPDATE versions SET rendition_id=?2 WHERE id=?1",
                    params![mv.before.id, mv.before.rendition_id],
                )
                .map_err(db_err)?;
            }
        }
        // Re-homed renditions return to the source; the
        // split-created ones go once they stand empty (the
        // DELETE's own guard), and the dissolution below
        // verifies none are left.
        for rend in &record.rehomed_renditions {
            let n = tx
                .execute(
                    "UPDATE renditions SET unit_id=?2 WHERE id=?1 AND unit_id=?3",
                    params![rend.id, record.source_unit_id, new_id],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err("拆出的形态已不在新模块名下，无法撤回拆出".into());
            }
        }
        for rend in &record.created_renditions {
            tx.execute(
                "DELETE FROM renditions WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM versions WHERE rendition_id=?1)",
                params![rend.id],
            )
            .map_err(db_err)?;
        }
        let left: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM renditions WHERE unit_id=?1",
                params![new_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if left > 0 {
            return Err("拆出的模块仍有形态未还原，无法撤回拆出".into());
        }
        tx.execute("DELETE FROM units WHERE id=?1", params![new_id])
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Redo a split-out that `undo_split_out_language_line`
    /// reversed (Ctrl+Y): the new module is reborn with its
    /// recorded row, its created renditions are re-created,
    /// the re-homed renditions flip back, and every moved
    /// version, small record and entry returns to its after
    /// image. Guards mirror the undo's: the new module's id
    /// must still be free, the moved versions must still
    /// equal their BEFORE images (an edit while the line
    /// lived back in the source refuses — re-splitting
    /// would carry it silently), and every small record
    /// and entry must still equal its before image.
    pub fn redo_split_out_language_line(
        &self,
        record: &SplitOutRecord,
    ) -> SResult<()> {
        let new_id = record.new_unit.id.as_str();
        let moving_ids: HashSet<String> = record
            .moved_versions
            .iter()
            .map(|m| m.before.id.clone())
            .collect();
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        if Self::object_exists_on(&tx, "unit", new_id)? {
            return Err("拆出的模块已重新存在，无法重做拆出".into());
        }
        if !Self::object_exists_on(&tx, "unit", &record.source_unit_id)? {
            return Err("原模块已不存在，无法重做拆出".into());
        }
        for mv in &record.moved_versions {
            let cur = Self::version_snap_on(&tx, &mv.before.id)?
                .ok_or("拆出的版本已不存在，无法重做拆出".to_string())?;
            if !Self::version_snap_same(&cur, &mv.before) {
                return Err(
                    "拆出的版本在撤回拆出后又被修改，无法重做拆出；重做会丢失这些修改"
                        .into(),
                );
            }
        }
        if !Self::use_sel_sets_same(
            &Self::use_sel_rows_on(&tx, &moving_ids)?,
            &record.use_sel_before,
        ) || !Self::lang_mount_sets_same(
            &Self::lang_mount_rows_on(&tx, &moving_ids)?,
            &record.mounts_before,
        ) {
            return Err(
                "拆出的版本记录在撤回拆出后又被修改，无法重做拆出；重做会丢失这些修改"
                    .into(),
            );
        }
        for mv in &record.bindings_moved {
            let cur: Option<String> = tx
                .query_row(
                    "SELECT unit_id FROM page_bindings WHERE id=?1",
                    params![mv.binding_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_err)?;
            if cur.as_deref() != Some(mv.from_unit_id.as_str()) {
                return Err(
                    "拆出涉及的页面绑定在撤回拆出后又被修改，无法重做拆出".into(),
                );
            }
        }
        // --- re-apply ---
        let u = &record.new_unit;
        tx.execute(
            "INSERT INTO units(id, name, folder_id, group_id, maintainer, lead_lang, description, current_revision, created_ms, sort) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                u.id,
                u.name,
                u.folder_id,
                u.group_id,
                u.maintainer,
                u.lead_lang,
                u.description,
                u.current_revision,
                u.created_ms,
                u.sort
            ],
        )
        .map_err(db_err)?;
        for rend in &record.created_renditions {
            tx.execute(
                "INSERT INTO renditions(id, unit_id, form, lang) VALUES(?1,?2,?3,?4)",
                params![rend.id, rend.unit_id, rend.form, rend.lang],
            )
            .map_err(db_err)?;
        }
        for rend in &record.rehomed_renditions {
            let n = tx
                .execute(
                    "UPDATE renditions SET unit_id=?2 WHERE id=?1 AND unit_id=?3",
                    params![rend.id, new_id, record.source_unit_id],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err("拆出的形态已不在原模块名下，无法重做拆出".into());
            }
        }
        for mv in &record.moved_versions {
            if mv.before.rendition_id != mv.after.rendition_id {
                tx.execute(
                    "UPDATE versions SET rendition_id=?2 WHERE id=?1",
                    params![mv.after.id, mv.after.rendition_id],
                )
                .map_err(db_err)?;
            }
        }
        Self::split_restore_small_rows(
            &tx,
            &moving_ids,
            &record.use_sel_after,
            &record.mounts_after,
        )?;
        for mv in &record.bindings_moved {
            tx.execute(
                "UPDATE page_bindings SET unit_id=?2 WHERE id=?1",
                params![mv.binding_id, mv.to_unit_id],
            )
            .map_err(db_err)?;
        }
        Self::split_swap_entry_rows(&tx, "index_commits", &record.entries, false)?;
        Self::split_swap_entry_rows(&tx, "assemblies", &record.assemblies, false)?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// The full undo capture of ONE version for the
    /// version-card merge (user ruling 2026-12-03, #31
    /// version card dropped onto a version card, same
    /// language): the row verbatim plus every tag and page
    /// binding addressed at it — exactly the rows
    /// `delete_version`'s cascade removes when the merge
    /// dissolves the source, so the undo can resurrect the
    /// version exactly. Language mounts and the use
    /// selection are NOT captured: the unit resurrection
    /// (`insert_unit_snapshot`) sets the same scope, and a
    /// dissolve drops them in both worlds.
    pub fn snapshot_version_full(
        &self,
        version_id: &str,
    ) -> SResult<(VersionRowSnap, Vec<VerTagRec>, Vec<PageBindingRec>)> {
        let row = self.snapshot_version_row(version_id)?;
        let tags = self.list_version_tags(version_id)?;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort FROM page_bindings WHERE from_version_id=?1 OR to_version_id=?1 ORDER BY created_ms, rowid",
            )
            .map_err(db_err)?;
        let bindings = stmt
            .query_map(params![version_id], |r| {
                Ok(PageBindingRec {
                    id: r.get(0)?,
                    unit_id: r.get(1)?,
                    from_version_id: r.get(2)?,
                    from_slot: r.get(3)?,
                    to_version_id: r.get(4)?,
                    to_slot: r.get(5)?,
                    kind: r.get(6)?,
                    author: r.get(7)?,
                    created_ms: r.get(8)?,
                    from_page_id: r.get(9)?,
                    to_page_id: r.get(10)?,
                    lang: r.get(11)?,
                    sort: r.get(12)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok((row, tags, bindings))
    }

    /// Undo a version-card merge (user ruling 2026-12-03):
    /// the merge appended the source version's whole page
    /// sequence into the target's editable endpoint (one
    /// row, extended in place — `dst_pre` / `dst_post` are
    /// that row before / after) and then dissolved the
    /// source through `delete_version`. The inverse writes
    /// the endpoint back to its pre-merge content and
    /// resurrects the source row with its tags and
    /// bindings. Guards, all before any write (undo_merge's
    /// in-place discipline): the endpoint must still equal
    /// its post-merge image; no binding created after the
    /// merge may address a page the restore removes (slots
    /// at or beyond the pre-merge page count); the source
    /// id must still be free.
    pub fn undo_merge_version(
        &self,
        src: &VersionRowSnap,
        tags: &[VerTagRec],
        bindings: &[PageBindingRec],
        dst_pre: &VersionRowSnap,
        dst_post: &VersionRowSnap,
    ) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let cur_post = Self::version_snap_on(&tx, &dst_post.id)?
            .ok_or("并入的目标版本已不存在，无法撤回并入".to_string())?;
        if !Self::version_snap_same(&cur_post, dst_post) {
            return Err(
                "目标版本在并入后又被修改，无法撤回并入；请先处理其后续修改"
                    .into(),
            );
        }
        let dangling: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM page_bindings WHERE (from_version_id=?1 AND from_slot>=?2) OR (to_version_id=?1 AND to_slot>=?2)",
                params![dst_post.id, dst_pre.page_count],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if dangling > 0 {
            return Err(
                "目标版本在并入后新增了指向被并入页的页面绑定，无法撤回并入"
                    .into(),
            );
        }
        let n = tx
            .execute(
                "UPDATE versions SET fragment_hash=?2, page_count=?3, pages_json=?4, text_all=?5, scripts_json=?6 WHERE id=?1 AND status IN ('draft','working')",
                params![
                    dst_pre.id,
                    dst_pre.fragment_hash,
                    dst_pre.page_count,
                    dst_pre.pages_json,
                    dst_pre.text_all,
                    dst_pre.scripts_json
                ],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("目标版本状态已变化，无法撤回并入".into());
        }
        if Self::object_exists_on(&tx, "version", &src.id)? {
            return Err("源版本已重新存在，无法撤回并入".into());
        }
        tx.execute(
            "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, published_ms, lang) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
            params![
                src.id,
                src.rendition_id,
                src.semver,
                src.major,
                src.minor,
                src.patch,
                src.basis_revision,
                src.author,
                src.note,
                src.created_ms,
                src.fragment_hash,
                src.page_count,
                src.pages_json,
                src.text_all,
                src.status,
                src.scripts_json,
                if src.status == "normal" || src.status == "recalled" {
                    src.created_ms
                } else {
                    0
                },
                // The row's own language stamp, restored
                // with the row (per-version language model):
                // without it the revived version silently
                // falls back to its rendition's birth
                // language, which need not be the language
                // the dissolved version carried.
                src.lang.clone()
            ],
        )
        .map_err(db_err)?;
        for t in tags {
            tx.execute(
                "INSERT INTO version_tags(id, version_id, dim, value, strength, author) VALUES(?1,?2,?3,?4,?5,?6)",
                params![t.id, t.version_id, t.dim, t.value, t.strength, t.author],
            )
            .map_err(db_err)?;
        }
        for b in bindings {
            tx.execute(
                "INSERT INTO page_bindings(id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                params![
                    b.id,
                    b.unit_id,
                    b.from_version_id,
                    b.from_slot,
                    b.to_version_id,
                    b.to_slot,
                    b.kind,
                    b.author,
                    b.created_ms,
                    b.from_page_id,
                    b.to_page_id,
                    b.lang,
                    b.sort
                ],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Redo a version-card merge `undo_merge_version`
    /// reversed (Ctrl+Y): write the endpoint's post-merge
    /// content back and dissolve the source again through
    /// the same cascade `delete_version` runs. Guards
    /// mirror redo_merge_new_draft's: the endpoint must
    /// still equal its pre-merge image, the resurrected
    /// source must still match its snapshot (row, tags and
    /// bindings all counted — an edit after the undo
    /// refuses, since dissolving would destroy it), and
    /// the publish-pin guard is re-checked.
    pub fn redo_merge_version(
        &self,
        src: &VersionRowSnap,
        tags: &[VerTagRec],
        bindings: &[PageBindingRec],
        dst_pre: &VersionRowSnap,
        dst_post: &VersionRowSnap,
    ) -> SResult<()> {
        let cur_pre = Self::version_snap_on(&self.conn, &dst_pre.id)?
            .ok_or("并入的目标版本已不存在，无法重做并入".to_string())?;
        if !Self::version_snap_same(&cur_pre, dst_pre) {
            return Err(
                "目标版本在撤回并入后已变化，无法重做并入".into(),
            );
        }
        let cur_src = Self::version_snap_on(&self.conn, &src.id)?
            .ok_or("源版本已不存在，无法重做并入".to_string())?;
        if !Self::version_snap_same(&cur_src, src) {
            return Err(
                "源版本在撤回并入后已被修改，无法重做并入；重做会丢失这些修改"
                    .into(),
            );
        }
        let refs: i64 = self
            .conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM page_bindings WHERE from_version_id=?1 OR to_version_id=?1) + (SELECT COUNT(*) FROM version_tags WHERE version_id=?1)",
                params![src.id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if refs as usize != bindings.len() + tags.len() {
            return Err(
                "源版本在撤回并入后新增了页面绑定或标签，无法重做并入".into(),
            );
        }
        let pinned_live: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id WHERE p.version_id = ?1 AND s.state = 'live'",
                params![src.id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if pinned_live > 0 {
            return Err(
                "源版本正被演示厅条目钉为正式版，不能重做并入；请先更新该条目的演示推送或将其下架"
                    .into(),
            );
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let n = tx
            .execute(
                "UPDATE versions SET fragment_hash=?2, page_count=?3, pages_json=?4, text_all=?5, scripts_json=?6 WHERE id=?1 AND status IN ('draft','working')",
                params![
                    dst_post.id,
                    dst_post.fragment_hash,
                    dst_post.page_count,
                    dst_post.pages_json,
                    dst_post.text_all,
                    dst_post.scripts_json
                ],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("目标版本状态已变化，无法重做并入".into());
        }
        // The dissolve, delete_version's cascade verbatim.
        tx.execute(
            "DELETE FROM version_tags WHERE version_id=?1",
            params![src.id],
        )
        .map_err(db_err)?;
        tx.execute(
            "DELETE FROM page_bindings WHERE from_version_id=?1 OR to_version_id=?1",
            params![src.id],
        )
        .map_err(db_err)?;
        tx.execute(
            "DELETE FROM version_lang_mounts WHERE version_id=?1",
            params![src.id],
        )
        .map_err(db_err)?;
        tx.execute(
            "DELETE FROM version_use_sel WHERE version_id=?1",
            params![src.id],
        )
        .map_err(db_err)?;
        tx.execute("DELETE FROM versions WHERE id=?1", params![src.id])
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Undo a batch of trash operations: drop the overlay rows
    /// the operations created, so the objects reappear exactly
    /// as they were. A row already gone with its object visible
    /// again was restored by hand in the meantime and counts as
    /// done; a row gone with its object ALSO gone means the
    /// object was purged — the whole batch refuses and nothing
    /// is restored (a partial undelete would misreport what the
    /// undo achieved). A row replaced by a NEWER trash row for
    /// the same object belongs to a later delete, not this one,
    /// and refuses likewise.
    pub fn undo_trash_restore(&self, rows: &[TrashRec]) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for row in rows {
            let by_id: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM trash_items WHERE id=?1",
                    params![row.id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if by_id > 0 {
                tx.execute("DELETE FROM trash_items WHERE id=?1", params![row.id])
                    .map_err(db_err)?;
                continue;
            }
            if !Self::object_exists_on(&tx, &row.kind, &row.object_id)? {
                return Err(format!(
                    "「{}」已被彻底删除，无法撤回",
                    if row.title.is_empty() {
                        row.object_id.clone()
                    } else {
                        row.title.clone()
                    }
                ));
            }
            let replaced: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM trash_items WHERE kind=?1 AND object_id=?2",
                    params![row.kind, row.object_id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if replaced > 0 {
                return Err(format!(
                    "「{}」已被再次移入回收站，无法撤回此前的删除",
                    if row.title.is_empty() {
                        row.object_id.clone()
                    } else {
                        row.title.clone()
                    }
                ));
            }
            // Object visible, no row: restored by hand already.
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Redo a batch of trash operations `undo_trash_restore`
    /// reversed (Ctrl+Y): re-apply the overlay rows for the
    /// recorded (kind, object) pairs — fresh row ids and a
    /// fresh deletion time, title / origin / deleted_by carried
    /// from the rows the undo dropped — and return the new rows
    /// (the redo's own counter-entry on the undo stack names
    /// exactly them). Guards, all before any write, mirroring
    /// `trash_add` and the undo's whole-batch discipline: every
    /// object must still exist (a purged object refuses the
    /// whole batch rather than re-trashing a subset), no object
    /// may already sit behind the overlay (a later delete owns
    /// its state now), and a version a live showroom item pins
    /// refuses with `trash_add`'s own wording.
    pub fn redo_trash_apply(&self, rows: &[TrashRec]) -> SResult<Vec<TrashRec>> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for row in rows {
            let title = if row.title.is_empty() {
                row.object_id.clone()
            } else {
                row.title.clone()
            };
            if !Self::object_exists_on(&tx, &row.kind, &row.object_id)? {
                return Err(format!("「{title}」已被彻底删除，无法重做删除"));
            }
            let existing: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM trash_items WHERE kind=?1 AND object_id=?2",
                    params![row.kind, row.object_id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if existing > 0 {
                return Err(format!(
                    "「{title}」已被再次移入回收站，无法重做此前的删除"
                ));
            }
            if row.kind == "version" {
                let pinned_live: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM showroom_pins p JOIN showroom s ON s.id = p.showroom_id WHERE p.version_id = ?1 AND s.state = 'live'",
                        params![row.object_id],
                        |r| r.get(0),
                    )
                    .map_err(db_err)?;
                if pinned_live > 0 {
                    return Err(
                        "该版本正被演示厅条目钉为正式版，不能删除；请先更新该条目的演示推送或将其下架"
                            .into(),
                    );
                }
            }
        }
        let mut fresh: Vec<TrashRec> = Vec::with_capacity(rows.len());
        for row in rows {
            let rec = TrashRec {
                id: new_id("trs"),
                kind: row.kind.clone(),
                object_id: row.object_id.clone(),
                title: row.title.clone(),
                origin: row.origin.clone(),
                deleted_by: row.deleted_by.clone(),
                deleted_ms: now_ms(),
            };
            tx.execute(
                "INSERT INTO trash_items(id, kind, object_id, title, origin, deleted_by, deleted_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    rec.id,
                    rec.kind,
                    rec.object_id,
                    rec.title,
                    rec.origin,
                    rec.deleted_by,
                    rec.deleted_ms
                ],
            )
            .map_err(db_err)?;
            fresh.push(rec);
        }
        tx.commit().map_err(db_err)?;
        Ok(fresh)
    }

    /// Every folder's tree position within one sidebar scope
    /// (see FolderPosition).
    pub fn snapshot_folder_positions(&self, scope: &str) -> SResult<Vec<FolderPosition>> {
        Ok(self
            .list_folders_in(scope)?
            .into_iter()
            .map(|f| FolderPosition {
                id: f.id,
                parent_id: f.parent_id,
                sort: f.sort,
            })
            .collect())
    }

    /// Write a folder-position snapshot back (the inverse of a
    /// folder move): each listed folder regains its recorded
    /// parent and seat. Folders created since keep their rows;
    /// folders deleted since are skipped by the UPDATE itself.
    /// The snapshot is one consistent forest state, so writing
    /// a subset of it back cannot mint a cycle.
    pub fn restore_folder_positions(&self, rows: &[FolderPosition]) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for row in rows {
            tx.execute(
                "UPDATE folders SET parent_id=?2, sort=?3 WHERE id=?1",
                params![row.id, row.parent_id, row.sort],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Guarded form of `restore_folder_positions` (multi-open
    /// §4.5): the same current-value comparison as
    /// `restore_unit_positions_checked`, over the folder tree —
    /// `expect` is the scope's post-operation image; a folder
    /// whose parent or seat moved since (another window on
    /// this library) refuses the whole restore and writes
    /// nothing. Folders created or deleted since the snapshot
    /// are not compared, mirroring the unit guard.
    pub fn restore_folder_positions_checked(
        &self,
        rows: &[FolderPosition],
        expect: &[FolderPosition],
    ) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let mut stmt = tx
            .prepare("SELECT id, parent_id, sort FROM folders")
            .map_err(db_err)?;
        let current = stmt
            .query_map([], |r| {
                Ok(FolderPosition {
                    id: r.get(0)?,
                    parent_id: r.get(1)?,
                    sort: r.get(2)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        drop(stmt);
        let cur: std::collections::HashMap<&str, (Option<&str>, i64)> = current
            .iter()
            .map(|p| (p.id.as_str(), (p.parent_id.as_deref(), p.sort)))
            .collect();
        let mut diverged = 0usize;
        for e in expect {
            if let Some(c) = cur.get(e.id.as_str()) {
                if *c != (e.parent_id.as_deref(), e.sort) {
                    diverged += 1;
                }
            }
        }
        if diverged > 0 {
            return Err(format!(
                "文件夹位置已在其他窗口发生变化（{diverged} 个文件夹的位置不同），撤销已取消，以免覆盖新的排序"
            ));
        }
        for row in rows {
            tx.execute(
                "UPDATE folders SET parent_id=?2, sort=?3 WHERE id=?1",
                params![row.id, row.parent_id, row.sort],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Whether a folder still holds anything (child folders,
    /// units or indexes homed in it) — the create-undo guard:
    /// un-creating a folder that has since gained content would
    /// have to move that content somewhere, which is a different
    /// operation than the undo of its creation.
    pub fn folder_has_contents(&self, id: &str) -> SResult<bool> {
        let n: i64 = self
            .conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM folders WHERE parent_id=?1) + (SELECT COUNT(*) FROM units WHERE folder_id=?1) + (SELECT COUNT(*) FROM indexes_tbl WHERE folder_id=?1)",
                params![id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(n > 0)
    }

    /// One folder row, verbatim (redo support): the capture a
    /// folder-creation undo takes before the create is reversed,
    /// so the redo can re-insert the folder with its recorded
    /// identity and fields instead of minting a look-alike.
    /// None when the folder is already gone.
    pub fn snapshot_folder_row(&self, id: &str) -> SResult<Option<FolderRec>> {
        Ok(self.list_folders()?.into_iter().find(|f| f.id == id))
    }

    /// Re-insert one folder row (the redo of a folder creation
    /// the undo deleted): the recorded id must still be free
    /// and the recorded parent must still exist — a collision
    /// or a dangling parent refuses rather than resurrecting
    /// the folder into a different tree than the one it was
    /// created in.
    pub fn restore_folder_row(&self, f: &FolderRec) -> SResult<()> {
        let exists: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM folders WHERE id=?1",
                params![f.id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if exists > 0 {
            return Err("该文件夹已被重新创建，无法重做新建".into());
        }
        if let Some(p) = &f.parent_id {
            let parent_exists: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM folders WHERE id=?1",
                    params![p],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if parent_exists == 0 {
                return Err("父文件夹已不存在，无法重做新建".into());
            }
        }
        self.conn
            .execute(
                "INSERT INTO folders(id, name, parent_id, sort, main_index_id, scope, color, note, origin) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    f.id,
                    f.name,
                    f.parent_id,
                    f.sort,
                    f.main_index_id,
                    f.scope,
                    f.color,
                    f.note,
                    f.origin
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// The pre-image of a folder delete (see
    /// FolderDeleteSnapshot), gathered with the same walks
    /// `delete_folder` performs — read-only, so taking the
    /// snapshot never disturbs the delete that follows it.
    pub fn snapshot_folder_delete(
        &self,
        id: &str,
        mode: FolderDeleteMode,
    ) -> SResult<FolderDeleteSnapshot> {
        let all = self.list_folders()?;
        let Some(root) = all.iter().find(|f| f.id == id) else {
            return Err("文件夹不存在".into());
        };
        let root = root.clone();
        match mode {
            FolderDeleteMode::Lift => {
                let lifted_children = all
                    .iter()
                    .filter(|f| f.parent_id.as_deref() == Some(id))
                    .map(|f| f.id.clone())
                    .collect();
                let mut stmt = self
                    .conn
                    .prepare("SELECT id FROM units WHERE folder_id=?1")
                    .map_err(db_err)?;
                let lifted_units = stmt
                    .query_map(params![id], |r| r.get::<_, String>(0))
                    .map_err(db_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(db_err)?;
                drop(stmt);
                let mut stmt = self
                    .conn
                    .prepare("SELECT id FROM indexes_tbl WHERE folder_id=?1")
                    .map_err(db_err)?;
                let lifted_indexes = stmt
                    .query_map(params![id], |r| r.get::<_, String>(0))
                    .map_err(db_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(db_err)?;
                Ok(FolderDeleteSnapshot {
                    trash_mode: false,
                    root,
                    subtree: Vec::new(),
                    lifted_children,
                    lifted_units,
                    lifted_indexes,
                    contents: Vec::new(),
                })
            }
            FolderDeleteMode::Trash => {
                // The subtree walk, delete_folder's own: this
                // folder plus every descendant, breadth by
                // repeated passes over the folder list.
                let mut subtree_ids: Vec<String> = vec![id.to_string()];
                let mut grew = true;
                while grew {
                    grew = false;
                    for f in &all {
                        if let Some(p) = f.parent_id.as_deref() {
                            if subtree_ids.iter().any(|x| x == p)
                                && !subtree_ids.iter().any(|x| x == &f.id)
                            {
                                subtree_ids.push(f.id.clone());
                                grew = true;
                            }
                        }
                    }
                }
                let subtree: Vec<FolderRec> = subtree_ids
                    .iter()
                    .skip(1)
                    .filter_map(|fid| all.iter().find(|f| &f.id == fid).cloned())
                    .collect();
                let mut contents: Vec<FolderTrashContent> = Vec::new();
                let mut index_ids: Vec<String> = Vec::new();
                for fid in &subtree_ids {
                    let mut stmt = self
                        .conn
                        .prepare("SELECT id, name FROM units WHERE folder_id=?1")
                        .map_err(db_err)?;
                    let units = stmt
                        .query_map(params![fid], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                        })
                        .map_err(db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_err)?;
                    drop(stmt);
                    for (uid, name) in units {
                        let had = self.trash_find("unit", &uid)?.is_some();
                        contents.push(FolderTrashContent {
                            kind: "unit".into(),
                            object_id: uid,
                            title: name,
                            had_trash_row: had,
                        });
                    }
                    let mut stmt = self
                        .conn
                        .prepare("SELECT id, name FROM indexes_tbl WHERE folder_id=?1")
                        .map_err(db_err)?;
                    let indexes = stmt
                        .query_map(params![fid], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                        })
                        .map_err(db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_err)?;
                    drop(stmt);
                    for (xid, name) in indexes {
                        let had = self.trash_find("index", &xid)?.is_some();
                        contents.push(FolderTrashContent {
                            kind: "index".into(),
                            object_id: xid.clone(),
                            title: name,
                            had_trash_row: had,
                        });
                        index_ids.push(xid);
                    }
                }
                for xid in &index_ids {
                    let mut stmt = self
                        .conn
                        .prepare("SELECT id, title FROM showroom WHERE source_index_id=?1")
                        .map_err(db_err)?;
                    let items = stmt
                        .query_map(params![xid], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                        })
                        .map_err(db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(db_err)?;
                    drop(stmt);
                    for (sid, title) in items {
                        let had = self.trash_find("showroom", &sid)?.is_some();
                        contents.push(FolderTrashContent {
                            kind: "showroom".into(),
                            object_id: sid,
                            title,
                            had_trash_row: had,
                        });
                    }
                }
                Ok(FolderDeleteSnapshot {
                    trash_mode: true,
                    root,
                    subtree,
                    lifted_children: Vec::new(),
                    lifted_units: Vec::new(),
                    lifted_indexes: Vec::new(),
                    contents,
                })
            }
        }
    }

    /// Undo a folder delete from its pre-image: re-insert the
    /// folder rows, then reverse the mode's content effect —
    /// trash mode drops the trash rows the delete created (rows
    /// an object already had stay: they are an earlier delete's,
    /// not this one's), lift mode homes the lifted children /
    /// units / indexes back, but only those still sitting at
    /// the recorded lift target (one re-homed since belongs to
    /// its newer home, and the undo leaves it there). Guards
    /// before any write: no folder row with a recorded id may
    /// exist again, and in trash mode every content object must
    /// still exist — a purged object refuses the whole restore
    /// rather than resurrecting a folder around a hole.
    pub fn restore_folder_delete(&self, snap: &FolderDeleteSnapshot) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for f in std::iter::once(&snap.root).chain(snap.subtree.iter()) {
            let exists: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM folders WHERE id=?1",
                    params![f.id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if exists > 0 {
                return Err("该文件夹已被重新创建，无法撤回删除".into());
            }
        }
        if snap.trash_mode {
            for c in &snap.contents {
                if !Self::object_exists_on(&tx, &c.kind, &c.object_id)? {
                    return Err(format!(
                        "「{}」已被彻底删除，无法撤回删除文件夹",
                        if c.title.is_empty() {
                            c.object_id.clone()
                        } else {
                            c.title.clone()
                        }
                    ));
                }
            }
        }
        for f in std::iter::once(&snap.root).chain(snap.subtree.iter()) {
            tx.execute(
                "INSERT INTO folders(id, name, parent_id, sort, main_index_id, scope, color, note, origin) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    f.id,
                    f.name,
                    f.parent_id,
                    f.sort,
                    f.main_index_id,
                    f.scope,
                    f.color,
                    f.note,
                    f.origin
                ],
            )
            .map_err(db_err)?;
        }
        if snap.trash_mode {
            for c in &snap.contents {
                if c.had_trash_row {
                    continue;
                }
                // A row already gone was restored by hand in the
                // meantime; the DELETE simply finds nothing.
                tx.execute(
                    "DELETE FROM trash_items WHERE kind=?1 AND object_id=?2",
                    params![c.kind, c.object_id],
                )
                .map_err(db_err)?;
            }
        } else {
            let lift_to = snap.root.parent_id.clone();
            for child in &snap.lifted_children {
                tx.execute(
                    "UPDATE folders SET parent_id=?2 WHERE id=?1 AND parent_id IS ?3",
                    params![child, snap.root.id, lift_to],
                )
                .map_err(db_err)?;
            }
            for uid in &snap.lifted_units {
                tx.execute(
                    "UPDATE units SET folder_id=?2 WHERE id=?1 AND folder_id IS ?3",
                    params![uid, snap.root.id, lift_to],
                )
                .map_err(db_err)?;
            }
            for xid in &snap.lifted_indexes {
                tx.execute(
                    "UPDATE indexes_tbl SET folder_id=?2 WHERE id=?1 AND folder_id IS ?3",
                    params![xid, snap.root.id, lift_to],
                )
                .map_err(db_err)?;
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Redo a folder delete `restore_folder_delete` reversed
    /// (Ctrl+Y): re-run the delete the snapshot describes —
    /// same root, same mode — against the CURRENT tree, and
    /// return the fresh pre-image the delete actually consumed
    /// (the redo's counter-entry on the undo stack names that
    /// one, so an undo of the redo restores what the redo
    /// really took, including anything homed into the folder
    /// after the original undo). The snapshot is re-taken with
    /// `snapshot_folder_delete`'s own walk and the delete runs
    /// through `delete_folder` itself, so the redo can never
    /// diverge from the forward operation's semantics. The
    /// root must still exist; a root deleted again by hand in
    /// the meantime refuses.
    pub fn redo_folder_delete(
        &self,
        snap: &FolderDeleteSnapshot,
        deleted_by: &str,
    ) -> SResult<FolderDeleteSnapshot> {
        if self.snapshot_folder_row(&snap.root.id)?.is_none() {
            return Err("文件夹已不存在，无法重做删除".into());
        }
        let mode = if snap.trash_mode {
            FolderDeleteMode::Trash
        } else {
            FolderDeleteMode::Lift
        };
        let fresh = self.snapshot_folder_delete(&snap.root.id, mode)?;
        self.delete_folder(&snap.root.id, mode, deleted_by)?;
        Ok(fresh)
    }
}

/// The minimal zero-slide PPTX package: the fragment a
/// version with an empty page sequence carries (see
/// ensure_receiving_version). Four parts — content
/// types, the package rels, an empty presentation and
/// its empty rels — enough for the page machinery's
/// reads: `slides` finds an empty sldIdLst and `split`
/// yields zero single-page packages, so the version
/// reads as empty instead of unmaterialized.
fn empty_deck_bytes() -> SResult<Vec<u8>> {
    let mut parts = std::collections::BTreeMap::new();
    parts.insert(
        "[Content_Types].xml".to_string(),
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
            "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">",
            "<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>",
            "<Default Extension=\"xml\" ContentType=\"application/xml\"/>",
            "<Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>",
            "</Types>"
        )
        .as_bytes()
        .to_vec(),
    );
    parts.insert(
        "_rels/.rels".to_string(),
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
            "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
            "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"ppt/presentation.xml\"/>",
            "</Relationships>"
        )
        .as_bytes()
        .to_vec(),
    );
    parts.insert(
        "ppt/presentation.xml".to_string(),
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
            "<p:presentation xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" ",
            "xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" ",
            "xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">",
            "<p:sldMasterIdLst/><p:sldIdLst/>",
            "<p:sldSz cx=\"9144000\" cy=\"6858000\" type=\"screen4x3\"/>",
            "<p:notesSz cx=\"6858000\" cy=\"9144000\"/>",
            "</p:presentation>"
        )
        .as_bytes()
        .to_vec(),
    );
    parts.insert(
        "ppt/_rels/presentation.xml.rels".to_string(),
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
            "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
            "</Relationships>"
        )
        .as_bytes()
        .to_vec(),
    );
    crate::pptx::Package { parts }
        .to_bytes()
        .map_err(|e| e.to_string())
}
