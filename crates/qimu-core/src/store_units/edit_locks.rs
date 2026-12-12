//! Page edit locks (multi-open lease): claim / release /
//! holder over the `edit_locks` table. Split out of the
//! retired lifecycle module in retire batch 5 — the lock
//! trio is the one survivor of the old version lifecycle
//! face, and the table stays.

use super::*;

impl Store {

    /// Claim (or refresh) the page edit lock under
    /// `lock_key` for one client instance (page edit lock,
    /// phase 1 — design ~/workspace/qimu-pagelock/DESIGN.md
    /// §5.2/§5.3; the split lease's `claim_pending_import`
    /// discipline, moved to a table of its own because the
    /// lock's metadata outgrows three columns and the
    /// versions row is too hot to grow lease columns). The
    /// claim is ONE conditional upsert: it lands only when
    /// the key is free, when its beat has gone stale
    /// (`beat_ms <= stale_before_ms`), or when the caller
    /// already holds it — in which case the same statement
    /// is the heartbeat, restamping `beat_ms`. `started_ms`
    /// survives a self-refresh (a session's start never
    /// drifts) and resets on a takeover. A single statement
    /// is its own transaction and SQLite serializes writers
    /// (WAL + busy_timeout), so two instances racing one key
    /// cannot both observe it free — exactly one holds it
    /// afterwards. Returns whether the caller holds the
    /// lock afterwards, plus the holder row when it does
    /// not (the contention face's evidence).
    pub fn claim_edit_lock(
        &self,
        lock_key: &str,
        version_id: &str,
        unit_id: &str,
        rendition_id: &str,
        entry_slot: i64,
        entry_page_id: &str,
        pid: i64,
        boot: &str,
        now_ms: i64,
        stale_before_ms: i64,
    ) -> SResult<(bool, Option<EditLockRec>)> {
        self.conn
            .execute(
                "INSERT INTO edit_locks(lock_key, version_id, unit_id, rendition_id, entry_slot, entry_page_id, holder_pid, holder_boot, started_ms, beat_ms) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?9) \
                 ON CONFLICT(lock_key) DO UPDATE SET \
                   version_id=excluded.version_id, unit_id=excluded.unit_id, rendition_id=excluded.rendition_id, \
                   entry_slot=excluded.entry_slot, entry_page_id=excluded.entry_page_id, \
                   holder_pid=excluded.holder_pid, holder_boot=excluded.holder_boot, \
                   started_ms=CASE WHEN edit_locks.holder_pid=?7 AND edit_locks.holder_boot=?8 THEN edit_locks.started_ms ELSE excluded.started_ms END, \
                   beat_ms=excluded.beat_ms \
                 WHERE edit_locks.beat_ms<=?10 OR (edit_locks.holder_pid=?7 AND edit_locks.holder_boot=?8)",
                params![
                    lock_key,
                    version_id,
                    unit_id,
                    rendition_id,
                    entry_slot,
                    entry_page_id,
                    pid,
                    boot,
                    now_ms,
                    stale_before_ms
                ],
            )
            .map_err(db_err)?;
        let holder = self.edit_lock_holder(lock_key)?;
        let claimed = holder
            .as_ref()
            .is_some_and(|h| h.holder_pid == pid && h.holder_boot == boot);
        Ok((claimed, if claimed { None } else { holder }))
    }

    /// Release the caller's own edit lock. The identity
    /// predicate makes the delete structurally unable to
    /// drop another instance's row.
    pub fn release_edit_lock(&self, lock_key: &str, pid: i64, boot: &str) -> SResult<()> {
        self.conn
            .execute(
                "DELETE FROM edit_locks WHERE lock_key=?1 AND holder_pid=?2 AND holder_boot=?3",
                params![lock_key, pid, boot],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// The current holder row of one edit lock key, if any
    /// (the contention face and phase 2's write-gate checks
    /// read through here).
    pub fn edit_lock_holder(&self, lock_key: &str) -> SResult<Option<EditLockRec>> {
        let rec = self
            .conn
            .query_row(
                "SELECT lock_key, version_id, unit_id, rendition_id, entry_slot, entry_page_id, holder_pid, holder_boot, started_ms, beat_ms FROM edit_locks WHERE lock_key=?1",
                params![lock_key],
                |r| {
                    Ok(EditLockRec {
                        lock_key: r.get(0)?,
                        version_id: r.get(1)?,
                        unit_id: r.get(2)?,
                        rendition_id: r.get(3)?,
                        entry_slot: r.get(4)?,
                        entry_page_id: r.get(5)?,
                        holder_pid: r.get(6)?,
                        holder_boot: r.get(7)?,
                        started_ms: r.get(8)?,
                        beat_ms: r.get(9)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)?;
        Ok(rec)
    }

}
