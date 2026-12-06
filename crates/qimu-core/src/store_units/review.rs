//! Version review marks (user ruling 2026-12-04): ONE flag
//! per version with two source wordings — a version born
//! from AI translation carries the `machine` mark (shown as
//! 「机翻」); a mark a human puts on a version is `manual`
//! (shown as 「需复核」). The mark is a pure reminder bit:
//! it gates no publish, no export, no action anywhere.
//!
//! The one write discipline is the toolbar 人工复核 seat's
//! toggle: a marked version's mark clears (a human has
//! reviewed it), an unmarked version gains a manual mark.
//! Birth marking happens at the translation landing, which
//! sets the `machine` mark on the version it just created.

use super::*;

impl Store {
    pub fn get_review_mark(&self, version_id: &str) -> SResult<Option<ReviewMarkRec>> {
        self.conn
            .query_row(
                "SELECT version_id, source, marked_ms FROM version_review_marks WHERE version_id=?1",
                params![version_id],
                |r| {
                    Ok(ReviewMarkRec {
                        version_id: r.get(0)?,
                        source: r.get(1)?,
                        marked_ms: r.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)
    }

    /// Set (or refresh) a version's review mark. The source
    /// is validated against the two wordings the model
    /// knows; the version must exist — in EITHER version
    /// model: the mark table is keyed by version id alone
    /// and the two models' id namespaces never collide
    /// (line SR2-b: a canonical module version carries its
    /// mark in this same table, so the faces presenting it
    /// — the product face first — borrow the display from
    /// the one store).
    pub fn set_review_mark(&self, version_id: &str, source: &str) -> SResult<ReviewMarkRec> {
        if source != "machine" && source != "manual" {
            return Err(format!("复核标记来源无效：{source}").into());
        }
        let exists = self.get_version(version_id).is_ok()
            || matches!(self.get_module_version(version_id), Ok(Some(_)));
        if !exists {
            return Err(format!("版本不存在：{version_id}").into());
        }
        let marked_ms = now_ms();
        self.conn
            .execute(
                "INSERT INTO version_review_marks(version_id, source, marked_ms) VALUES(?1,?2,?3) ON CONFLICT(version_id) DO UPDATE SET source=excluded.source, marked_ms=excluded.marked_ms",
                params![version_id, source, marked_ms],
            )
            .map_err(db_err)?;
        Ok(ReviewMarkRec {
            version_id: version_id.to_string(),
            source: source.to_string(),
            marked_ms,
        })
    }

    /// Clear a version's review mark. Idempotent: clearing
    /// an unmarked version is not an error.
    pub fn clear_review_mark(&self, version_id: &str) -> SResult<()> {
        self.conn
            .execute(
                "DELETE FROM version_review_marks WHERE version_id=?1",
                params![version_id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// The toolbar seat's flip: a marked version's mark
    /// clears and `None` comes back; an unmarked version
    /// gains a `manual` mark and the fresh record comes
    /// back. The version must exist (checked on the set
    /// path; a mark can only exist on a live version, since
    /// version deletion cascades the mark away).
    pub fn toggle_review_mark(&self, version_id: &str) -> SResult<Option<ReviewMarkRec>> {
        if self.get_review_mark(version_id)?.is_some() {
            self.clear_review_mark(version_id)?;
            Ok(None)
        } else {
            Ok(Some(self.set_review_mark(version_id, "manual")?))
        }
    }

    /// Every review mark on one module's versions, as
    /// (version id, mark) pairs — the read the unit payload
    /// assembly ships to the faces that draw the chips.
    pub fn review_marks_by_version(
        &self,
        unit_id: &str,
    ) -> SResult<Vec<(String, ReviewMarkRec)>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT m.version_id, m.source, m.marked_ms FROM version_review_marks m \
                 JOIN versions v ON v.id = m.version_id \
                 JOIN renditions r ON r.id = v.rendition_id \
                 WHERE r.unit_id = ?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![unit_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    ReviewMarkRec {
                        version_id: r.get(0)?,
                        source: r.get(1)?,
                        marked_ms: r.get(2)?,
                    },
                ))
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }
}
