//! Merge snapshot capture faces: the whole-object images
//! the store's merge family (store_notify.rs) takes before
//! it writes — `snapshot_unit` / `snapshot_version_row` for
//! the merge pre-images, and the use-sel / lang-mount row
//! captures that ride `MergeRebinds`.
//!
//! This module was the store half of the client's session
//! undo (Ctrl+Z) until line R5F retired that machine under
//! ruling D4; every restore face went with it. Only the
//! merge's own capture faces remain — they are forward-
//! operation inputs, not an undo mechanism.

use crate::store::*;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;

impl Store {
    // ---------- merge snapshot captures ----------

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

    /// One version row, verbatim (see VersionRowSnap).
    pub fn snapshot_version_row(&self, version_id: &str) -> SResult<VersionRowSnap> {
        Self::version_snap_on(&self.conn, version_id)?
            .ok_or_else(|| "版本不存在".to_string())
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
}
