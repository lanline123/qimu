//! 调序落点统一接口（线 S8，用户裁定 2026-12-15：有卡片处
//! 六能力全支持，施工收敛为共享座位/服务、各面只接线）。
//!
//! Every card wall's drag drop lands through the ONE
//! `App::reorder(list_id, current, ids, before)` seat:
//! the dragged batch `ids` seats in front of `before`
//! (None = the list's end) within the list's current
//! display order, and the landing splits on ownership —
//! never on which wall asked:
//!
//! - Own data with a sort column (`products`,
//!   `product-materials:{product_id}`): the full new
//!   order rewrites the core sort column through the
//!   thin reorder routes (the columns stood ready; this
//!   line adds their write channel).
//! - The two merged showroom walls (`showroom:org`,
//!   `showroom:all`): the standing manual seat lists,
//!   through their own moves so the history record and
//!   the visible-end rule stay theirs.
//! - Everything else — another member's or a read-only
//!   list (`showroom:library` / `showroom:inbox` /
//!   `showroom:groups:{gid}` (keyed per group, line B),
//!   `favorites`, `products:personal` (a dispatched
//!   admin product's catalog order is the admin's; the
//!   employee's drag reseats only their own view order,
//!   tail line A), any future list):
//!   a PERSONAL seat list keyed by list_id, persisted
//!   in client-settings under `personal_seats`. The
//!   order is this client's view state only (the merged
//!   walls' discipline, extended per list): no record
//!   is written, a cached copy is untouched, and the
//!   favorites order lives locally exactly like this.
//!   Faces apply it with `apply_personal_seats` over
//!   their rows before rendering; a seat naming a row
//!   the list no longer carries is inert.
//!
//! Search / message / recent lists are exempt from drag
//! reorder (user ruling 2026-12-15) and never call here.

use super::*;

/// The pure seat arithmetic every landing shares: seat
/// `ids` (in their given order) in front of `before`
/// within `current`, or at its end. None when the drop
/// changes nothing or names a seat inside the batch —
/// the caller then stays silent (no write, no message),
/// the merged walls' standing rule.
pub(super) fn reorder_next(
    current: &[String],
    ids: &[String],
    before: Option<&str>,
) -> Option<Vec<String>> {
    if ids.is_empty() {
        return None;
    }
    if let Some(b) = before {
        if ids.iter().any(|id| id == b) {
            return None;
        }
    }
    let mut next: Vec<String> = current
        .iter()
        .filter(|id| !ids.contains(id))
        .cloned()
        .collect();
    let at = match before {
        Some(b) => next.iter().position(|id| id == b).unwrap_or(next.len()),
        None => next.len(),
    };
    for (k, id) in ids.iter().enumerate() {
        next.insert(at + k, id.clone());
    }
    if next == current {
        None
    } else {
        Some(next)
    }
}

/// Load the personal seat lists (client-settings
/// `personal_seats`: {list_id: [ids]}), the
/// load_all_wall_seats shape keyed per list.
pub(super) fn load_personal_seats(
) -> std::collections::HashMap<String, Vec<String>> {
    let mut out = std::collections::HashMap::new();
    if let Some(obj) = client_settings()["personal_seats"].as_object() {
        for (list_id, seats) in obj {
            if let Some(arr) = seats.as_array() {
                let ids: Vec<String> = arr
                    .iter()
                    .filter_map(|v| v.as_str().map(str::trim))
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                if !ids.is_empty() {
                    out.insert(list_id.clone(), ids);
                }
            }
        }
    }
    out
}

/// One paste batch's seam seat for decks that land
/// asynchronously (tail line B: an organization copy's
/// deck does not exist until its CanonLand flight lands,
/// so the seam cannot seat at paste time). The batch
/// identity + member index ride the flight; each landing
/// records through `canon_land_seat_record`, which
/// re-seats the landed subset in batch order before the
/// seam neighbour — completion order never scrambles the
/// batch. Local members record at paste time through the
/// same door, so a mixed batch keeps one order.
#[derive(Clone)]
pub(super) struct CanonLandSeat {
    pub(super) batch: String,
    pub(super) index: usize,
    pub(super) total: usize,
    pub(super) before: Option<String>,
}

impl App {
    /// Record one batch member's landing (Some(id)) or
    /// failure (None) and re-seat the landed subset at
    /// the batch's seam in batch order. The current order
    /// reads through the personal seats (the display
    /// order), never the raw list — seating must not wash
    /// away the standing personal order.
    pub(super) fn canon_land_seat_record(
        &mut self,
        seat: &CanonLandSeat,
        landed: Option<String>,
    ) {
        let entry = self
            .canon_land_seat_batches
            .entry(seat.batch.clone())
            .or_default();
        if !entry.iter().any(|(index, _)| *index == seat.index) {
            entry.push((seat.index, landed));
        }
        let mut members: Vec<(usize, String)> = entry
            .iter()
            .filter_map(|(index, id)| id.clone().map(|id| (*index, id)))
            .collect();
        members.sort_by_key(|(index, _)| *index);
        let done = entry.len() >= seat.total;
        let ids: Vec<String> = members.into_iter().map(|(_, id)| id).collect();
        if done {
            self.canon_land_seat_batches.remove(&seat.batch);
        }
        if ids.is_empty() {
            return;
        }
        let order = self.apply_personal_seats(
            "showroom:library",
            self.local_showroom
                .iter()
                .map(|e| s(e, "id"))
                .collect::<Vec<String>>(),
            |id| id.clone(),
        );
        self.reorder(
            "showroom:library",
            &order,
            &ids,
            seat.before.as_deref(),
        );
    }

    /// The one reorder landing (see the module doc).
    /// `current` is the list's full display order as the
    /// face renders it; returns true when a landing
    /// happened (a no-change drop returns false and
    /// stays silent). Own-data landings speak their own
    /// failure; the seat landings cannot fail.
    pub(super) fn reorder(
        &mut self,
        list_id: &str,
        current: &[String],
        ids: &[String],
        before: Option<&str>,
    ) -> bool {
        // The merged walls keep their own moves (history
        // record + visible-end seat): route, don't fork.
        match list_id {
            "showroom:org" => {
                self.deck_order_move(ids.to_vec(), before.map(str::to_string));
                return true;
            }
            "showroom:all" => {
                self.uni_order_move(ids.to_vec(), before.map(str::to_string));
                return true;
            }
            _ => {}
        }
        let Some(next) = reorder_next(current, ids, before) else {
            return false;
        };
        if list_id == "products" {
            match self.call_work(
                "POST",
                "/v1/products/reorder",
                Some(json!({ "ids": next })),
            ) {
                Ok(_) => {
                    self.products.stale = true;
                    true
                }
                Err(e) => {
                    self.msg = format!("调序失败：{e}");
                    false
                }
            }
        } else if let Some(pid) = list_id.strip_prefix("product-materials:") {
            match self.call_work(
                "POST",
                &format!("/v1/products/{pid}/materials/reorder"),
                Some(json!({ "ids": next })),
            ) {
                Ok(_) => true,
                Err(e) => {
                    self.msg = format!("调序失败：{e}");
                    false
                }
            }
        } else {
            // Personal seats: this client's view state,
            // persisted per list_id. The full order is
            // stored, so a row arriving later seats
            // behind the seated ones (apply_personal_seats).
            self.personal_seats.insert(list_id.to_string(), next);
            save_client_settings(json!({
                "personal_seats": self.personal_seats,
            }));
            true
        }
    }

    /// Re-seat one list's rows by its personal seat list
    /// (the merged walls' apply_manual_seats, keyed):
    /// seated rows lead in seat order, the rest keep
    /// their incoming order behind them. `id_of` reads
    /// the row's seat identity (the selection id the
    /// drag carries).
    pub(super) fn apply_personal_seats<T>(
        &self,
        list_id: &str,
        rows: Vec<T>,
        id_of: impl Fn(&T) -> String,
    ) -> Vec<T> {
        let Some(seats) = self.personal_seats.get(list_id) else {
            return rows;
        };
        if seats.is_empty() {
            return rows;
        }
        let mut rest = rows;
        let mut seated: Vec<T> = Vec::new();
        for id in seats {
            if let Some(pos) = rest.iter().position(|r| &id_of(r) == id) {
                seated.push(rest.remove(pos));
            }
        }
        seated.extend(rest);
        seated
    }
}
