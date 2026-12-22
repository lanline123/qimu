//! Update-effect statistics, the Store face (line C,
//! 我方新增): the connection-level counts live in
//! `module_model::update_effect_stats`; this wrapper adds
//! the one figure that needs the blob store — the bytes
//! de-duplication saved, sized from the stored packages
//! themselves. A package that cannot be read contributes
//! no bytes rather than an invented size.

use crate::store::*;

impl Store {
    /// The five update-effect counts for the month
    /// containing `now_ms` (UTC+8 month boundary, the
    /// client's display caliber). An untouched library
    /// reads zero everywhere; the auto-update counts only
    /// cover landings recorded since the event ledger
    /// started (`events_since_ms`).
    pub fn update_effect_stats(
        &self,
        now_ms: i64,
    ) -> SResult<crate::module_model::UpdateEffectStats> {
        let month_start = crate::module_model::month_start_ms_utc8(now_ms);
        let (mut stats, dedup_groups) =
            crate::module_model::update_effect_stats(&self.conn, month_start)
                .map_err(db_err)?;
        let mut saved: i64 = 0;
        for (hash, extra_copies) in dedup_groups {
            // Local file first (a metadata read, no bytes
            // pulled); fall back to the blob backend for
            // non-local storage. Either failing leaves this
            // group's bytes uncounted, never guessed.
            let size = std::fs::metadata(self.file_path(&hash))
                .map(|m| m.len() as i64)
                .ok()
                .or_else(|| {
                    self.file_reader(&hash).ok()?.stored_size().and_then(|size| i64::try_from(size).ok())
                });
            if let Some(size) = size {
                saved = saved.saturating_add(extra_copies.saturating_mul(size));
            }
        }
        stats.dedup_saved_bytes = saved;
        Ok(stats)
    }
}
