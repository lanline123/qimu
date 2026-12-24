//! The product page (product module phase 1, 2026-11-30):
//! a top-level board beside 演示厅 / 索引 / 页面 — sidebar
//! with a folder tree, a wall of product cards (a card
//! designed for products, not a deck card copy), and a drill
//! detail aggregating the product's related materials (PPT
//! decks / indexes, PDF documents, links).
//!
//! Products are working data: every read and write goes
//! through call_work, so the local library serves what it
//! holds and products it does not hold (shared to the
//! signed-in user, or server-dispatched) fall through to
//! REST. The wall does not split by origin (user ruling
//! 2026-11-30): local and dispatched products share one
//! wall — a dispatched card carries a cloud tag instead of
//! an origin chip, and offers 缓存 / 取消缓存 in the showroom
//! deck card's posture (cache = land the product and its
//! material rows in the local library; uncache = drop that
//! copy, back to reference-only). The dispatched catalog
//! itself stays behind the enterprise gate on the server
//! (see /v1/products/dispatched); the hint about that gate
//! lives only in the settings page's 产品下发 row, never on
//! this page.

use super::*;

/// The cloud tag (user ruling 2026-11-30): a server-dispatched
/// product wears no origin chip — wherever its origin shows,
/// it is this tag: the 11px globe badge the server-synced
/// sidebar folders wear (same icon, same tint, same
/// 「来自服务器」 hover), with a weak text label. Local
/// products wear nothing.
fn pd_cloud_tag(ui: &mut egui::Ui) {
    let (slot, resp) = ui.allocate_exact_size(egui::vec2(11.0, 18.0), egui::Sense::hover());
    let icon_rect = egui::Rect::from_center_size(slot.center(), egui::vec2(11.0, 11.0));
    ChromeIcon::Globe
        .image(11.0, palette_color(ICON_TINT))
        .paint_at(ui, icon_rect);
    resp.on_hover_text(tr("来自服务器"));
    ui.label(
        egui::RichText::new(tr("服务器下发"))
            .size(11.0)
            .color(palette_color(TEXT_WEAK)),
    );
}

/// The latest active formal version of a canonical
/// module detail read (id + number): the greatest version
/// number among its formal rows — the canonical face's
/// own latest-formal rule, mirrored for the add-material
/// panel's module_version rows (line SR2-a).
fn pd_latest_formal(versions: &[Value]) -> Option<(String, String)> {
    versions
        .iter()
        .filter(|v| s(v, "kind") == "formal")
        .max_by_key(|v| qimu_core::semver::SemVer::parse_lenient(&s(v, "number")))
        .map(|v| (s(v, "id"), s(v, "number")))
}

/// The cross-folder wall drag seat the product wall and
/// the product-material wall share (user report
/// 2026-12-24, the #20 / #30 caliber carried to both
/// product faces): the placeholder seat carries its
/// target folder — `Shown(folder, before)` inserts the
/// placeholder slots in `folder`'s group (None = the
/// unfiled group) in front of `before` (None = the
/// group's end) and removes the dragged cards from
/// every group's display, so the source group collapses
/// and the target group opens the slots; a drop there
/// re-files and seats in one motion. `Unset` stands
/// between the press and the arm (and for a batch
/// spanning folders before the pointer names a landing);
/// `Withdrawn` is the pointer standing outside every
/// landing (the sidebar / material tree, off the wall)
/// — the dragged cards stand back in place washed and
/// no placeholder shows, so a release there lands
/// nothing on the wall. The shared dragfloat seat only
/// ever placeholders the batch's home group, so this
/// face keeps its own seat state (egui temp data, keyed
/// per wall) instead of widening the shared machine.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
enum PdDragPlaceholder {
    #[default]
    Unset,
    Shown(Option<String>, Option<String>),
    Withdrawn,
}

/// One wall's drag bookkeeping: the batch the standing
/// seat belongs to (a seat an earlier drag left never
/// seeds a new one), the placeholder seat and its
/// hysteresis anchor, and the previous render's
/// geometry the candidate resolves against — the
/// staying cards' layout rects with their folders, the
/// section blocks (made contiguous, so the gap between
/// sections belongs to the section above it), and the
/// shown placeholder slots' rects (the keep zone: a
/// pointer standing on the opened slots keeps the seat
/// that opened them). Geometry is stored on every
/// render, drag or not, so the frame a drag arms
/// already judges against where the cards stand.
#[derive(Clone, Default)]
struct PdDragWallState {
    dragged: Vec<String>,
    placeholder: PdDragPlaceholder,
    anchor: Option<egui::Pos2>,
    cards: Vec<(String, Option<String>, egui::Rect)>,
    blocks: Vec<(Option<String>, egui::Rect)>,
    placeholders: Vec<egui::Rect>,
}

/// What one render of a wall drag shows and lands:
/// `shown` is the placeholder seat this frame renders,
/// `drop` the seat a release this frame lands (the
/// shown seat while the pointer still stands on a
/// landing, the candidate as the fallback for a
/// same-frame jump into a group where no placeholder
/// stood yet — the #30 release rule).
#[derive(Clone, Default)]
struct PdDragWallFrame {
    shown: Option<(Option<String>, Option<String>)>,
    drop: Option<(Option<String>, Option<String>)>,
}

fn pd_drag_wall_id(key: &str) -> egui::Id {
    egui::Id::new(("pd-drag-wall", key.to_string()))
}

fn pd_drag_wall_load(ui: &egui::Ui, key: &str) -> PdDragWallState {
    ui.data_mut(|d| d.get_temp::<PdDragWallState>(pd_drag_wall_id(key)))
        .unwrap_or_default()
}

fn pd_drag_wall_save(ui: &egui::Ui, key: &str, state: PdDragWallState) {
    ui.data_mut(|d| d.insert_temp(pd_drag_wall_id(key), state));
}

/// Leave this render's geometry for the next frame's
/// candidate, keeping the standing seat untouched.
fn pd_drag_wall_geometry(
    ui: &egui::Ui,
    key: &str,
    cards: Vec<(String, Option<String>, egui::Rect)>,
    blocks: Vec<(Option<String>, egui::Rect)>,
    placeholders: Vec<egui::Rect>,
) {
    let mut state = pd_drag_wall_load(ui, key);
    state.cards = cards;
    // Contiguous blocks: the inter-section gap reads as
    // the upper section's append ground, never as the
    // seam target's below-the-wall fallback (which would
    // seat the last group from a gap mid-wall).
    let mut blocks = blocks;
    for at in 0..blocks.len().saturating_sub(1) {
        let next_top = blocks[at + 1].1.top();
        if blocks[at].1.bottom() < next_top {
            blocks[at].1.max.y = next_top;
        }
    }
    state.blocks = blocks;
    state.placeholders = placeholders;
    pd_drag_wall_save(ui, key, state);
}

/// No drag stands on this wall: retire the seat, keep
/// the geometry fresh for the frame one arms.
fn pd_drag_wall_idle(ui: &egui::Ui, key: &str) {
    let mut state = pd_drag_wall_load(ui, key);
    if !state.dragged.is_empty()
        || state.placeholder != PdDragPlaceholder::Unset
    {
        state.dragged.clear();
        state.placeholder = PdDragPlaceholder::Unset;
        state.anchor = None;
        pd_drag_wall_save(ui, key, state);
    }
}

/// The seat the dragged batch stands on before it
/// moves, inside its home group: in front of the first
/// non-dragged card behind it, or the group's end.
fn pd_drag_home_before(group: &[String], dragged: &[String]) -> Option<String> {
    let last = group.iter().rposition(|id| dragged.contains(id))?;
    group[last + 1..]
        .iter()
        .find(|id| !dragged.contains(id))
        .cloned()
}

/// A candidate `before` naming a dragged card itself
/// (the pointer over the batch's own standing place)
/// reads as the seat behind the batch in that group; a
/// `before` the target group no longer holds (stale
/// geometry) reads as the group's end.
fn pd_drag_normalize_before(
    group: &[String],
    dragged: &[String],
    before: Option<String>,
) -> Option<String> {
    match before {
        Some(id) if dragged.contains(&id) => {
            let at = group.iter().position(|g| g == &id).unwrap_or(0);
            group[at + 1..]
                .iter()
                .find(|g| !dragged.contains(g))
                .cloned()
        }
        Some(id) if group.contains(&id) => Some(id),
        _ => None,
    }
}

/// Settle the next placeholder state from this frame's
/// candidate (the #30 hysteresis, kept local with the
/// seat): while the candidate agrees with the shown
/// seat the anchor follows the pointer; while it
/// disagrees the seat stands until the pointer travels
/// past the dead zone from the anchor, damping the
/// geometry feedback of the placeholder shifting the
/// cards under a resting pointer.
fn pd_drag_next_placeholder(
    current: &PdDragPlaceholder,
    anchor: Option<egui::Pos2>,
    candidate: Option<(Option<String>, Option<String>)>,
    pos: egui::Pos2,
) -> (PdDragPlaceholder, Option<egui::Pos2>) {
    let held =
        anchor.is_some_and(|anchor| pos.distance(anchor) < 8.0);
    match candidate {
        Some((folder, before)) => match current {
            PdDragPlaceholder::Shown(f, b) if *f == folder && *b == before => {
                (PdDragPlaceholder::Shown(folder, before), Some(pos))
            }
            PdDragPlaceholder::Shown(..) | PdDragPlaceholder::Withdrawn
                if held =>
            {
                (current.clone(), anchor)
            }
            _ => (PdDragPlaceholder::Shown(folder, before), Some(pos)),
        },
        None => match current {
            PdDragPlaceholder::Shown(..) if held => {
                (current.clone(), anchor)
            }
            PdDragPlaceholder::Withdrawn => {
                (PdDragPlaceholder::Withdrawn, anchor)
            }
            _ => (PdDragPlaceholder::Withdrawn, Some(pos)),
        },
    }
}

/// The seat candidate under the pointer, over the
/// previous render's geometry: the shared seam target
/// across every presented group (empty groups and the
/// unfiled group included — their blocks are landings),
/// filtered to the folders this batch may land in
/// (`allowed`), with the shown placeholder slots as a
/// keep zone. Outside the wall clip, left of the wall
/// (the sidebar / material tree), above the first
/// section or well below the last, there is no landing.
fn pd_drag_candidate(
    state: &PdDragWallState,
    groups: &[(Option<String>, Vec<String>)],
    dragged: &[String],
    allowed: &dyn Fn(&Option<String>) -> bool,
    pos: egui::Pos2,
    clip: egui::Rect,
) -> Option<(Option<String>, Option<String>)> {
    if !clip.contains(pos) || state.blocks.is_empty() {
        return None;
    }
    let left = state
        .blocks
        .iter()
        .map(|(_, r)| r.left())
        .fold(f32::INFINITY, f32::min);
    let right = state
        .blocks
        .iter()
        .map(|(_, r)| r.right())
        .fold(f32::NEG_INFINITY, f32::max);
    let top = state.blocks[0].1.top();
    let bottom = state
        .blocks
        .iter()
        .map(|(_, r)| r.bottom())
        .fold(f32::NEG_INFINITY, f32::max);
    if pos.x < left - 14.0
        || pos.x > right + 14.0
        || pos.y < top - 14.0
        || pos.y > bottom + 64.0
    {
        return None;
    }
    if state.placeholders.iter().any(|r| r.contains(pos)) {
        if let PdDragPlaceholder::Shown(folder, before) = &state.placeholder {
            if allowed(folder) {
                return Some((folder.clone(), before.clone()));
            }
        }
    }
    let (folder, before) =
        drag_seam_target(&state.cards, &state.blocks, pos, None)?;
    if !allowed(&folder) {
        return None;
    }
    let group: Vec<String> = groups
        .iter()
        .find(|(f, _)| *f == folder)
        .map(|(_, ids)| ids.clone())
        .unwrap_or_default();
    Some((
        folder,
        pd_drag_normalize_before(&group, dragged, before),
    ))
}

/// Begin one wall render under an armed drag: settle
/// the placeholder seat this frame shows (a fresh batch
/// seats at its home place when it stands in one group,
/// so the wall does not jump as the float lifts; a
/// spanning batch seats where the pointer first names a
/// landing, re-homing every stray on the drop) and, on
/// the release frame, the seat the drop lands.
fn pd_drag_wall_begin(
    ui: &egui::Ui,
    key: &str,
    dragged: &[String],
    groups: &[(Option<String>, Vec<String>)],
    allowed: impl Fn(&Option<String>) -> bool,
) -> PdDragWallFrame {
    let pos =
        ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
    let released = ui.input(|i| i.pointer.any_released());
    let mut state = pd_drag_wall_load(ui, key);
    if state.dragged != dragged {
        state.dragged = dragged.to_vec();
        state.anchor = pos;
        let homes: Vec<&(Option<String>, Vec<String>)> = groups
            .iter()
            .filter(|(_, ids)| ids.iter().any(|id| dragged.contains(id)))
            .collect();
        state.placeholder = if homes.len() == 1
            && dragged.iter().all(|id| homes[0].1.contains(id))
        {
            PdDragPlaceholder::Shown(
                homes[0].0.clone(),
                pd_drag_home_before(&homes[0].1, dragged),
            )
        } else {
            PdDragPlaceholder::Unset
        };
    }
    let shown_seat = match &state.placeholder {
        PdDragPlaceholder::Shown(folder, before) => {
            Some((folder.clone(), before.clone()))
        }
        _ => None,
    };
    let candidate = if state.blocks.is_empty() {
        shown_seat.clone().filter(|(folder, _)| allowed(folder))
    } else {
        pos.and_then(|pos| {
            pd_drag_candidate(
                &state,
                groups,
                dragged,
                &allowed,
                pos,
                ui.clip_rect(),
            )
        })
    };
    if released {
        let drop = candidate.as_ref().map(|candidate| {
            shown_seat
                .clone()
                .filter(|(folder, _)| allowed(folder))
                .unwrap_or_else(|| candidate.clone())
        });
        let frame = PdDragWallFrame {
            shown: drop.clone(),
            drop,
        };
        state.dragged.clear();
        state.placeholder = PdDragPlaceholder::Unset;
        state.anchor = None;
        pd_drag_wall_save(ui, key, state);
        return frame;
    }
    match pos {
        Some(pos) => {
            let (placeholder, anchor) = pd_drag_next_placeholder(
                &state.placeholder,
                state.anchor,
                candidate,
                pos,
            );
            state.placeholder = placeholder;
            state.anchor = anchor;
        }
        None => {
            state.placeholder = PdDragPlaceholder::Withdrawn;
            state.anchor = None;
        }
    }
    let shown = match &state.placeholder {
        PdDragPlaceholder::Shown(folder, before) => {
            Some((folder.clone(), before.clone()))
        }
        _ => None,
    };
    pd_drag_wall_save(ui, key, state);
    PdDragWallFrame { shown, drop: None }
}

/// One group's display slots under the shown seat: the
/// dragged cards leave every group, the seat's group
/// opens one placeholder slot per dragged card at the
/// seat, the rest yield behind it. No seat shown
/// (withdrawn, a spanning batch before its first
/// landing): plain rows, the dragged cards standing
/// washed in place.
fn pd_drag_slots<'a>(
    group: &'a [Value],
    dragged: &[String],
    seat: Option<&(Option<String>, Option<String>)>,
    folder: &Option<String>,
) -> Vec<Option<&'a Value>> {
    match seat {
        Some((seat_folder, before)) => {
            let staying: Vec<&Value> = group
                .iter()
                .filter(|row| !dragged.contains(&s(row, "id")))
                .collect();
            if seat_folder == folder {
                let at = match before {
                    Some(before) => staying
                        .iter()
                        .position(|row| s(row, "id") == *before)
                        .unwrap_or(staying.len()),
                    None => staying.len(),
                };
                let mut slots: Vec<Option<&Value>> =
                    staying.into_iter().map(Some).collect();
                for k in 0..dragged.len() {
                    slots.insert(at + k, None);
                }
                slots
            } else {
                staying.into_iter().map(Some).collect()
            }
        }
        None => group.iter().map(Some).collect(),
    }
}

impl App {
    /// Refresh the product list + folder caches. Runs when
    /// the page's stale flag is set (page entry, toolbar
    /// refresh, any product mutation).
    ///
    /// Async P1-B (DESIGN §1.4 A class): the three reads ride
    /// the TaskManager — the local list leg first, the
    /// server-dispatched leg chained from its fill-in (it
    /// merges over the list's rows), the folders leg in
    /// parallel. The wall keeps its standing rows until the
    /// merged rows land whole; a failed leg leaves the wall
    /// with what it has, exactly the synchronous failure
    /// shape. A mutation that lands mid-flight re-arms
    /// `stale`, and the fill-in runs one more pass then.
    pub(super) fn reread_products(&mut self) {
        if let CallState::Pending { started, .. } = self.products.list_state {
            if started.elapsed() < std::time::Duration::from_secs(150) {
                return;
            }
        }
        self.products.stale = false;
        match self.remote_submit_work_get(
            RemoteKind::ProductsList,
            "products",
            "/v1/products".to_string(),
        ) {
            SubmitResult::Flight(token) => {
                self.products.list_state = CallState::Pending {
                    token,
                    started: std::time::Instant::now(),
                };
            }
            SubmitResult::Gated(_) | SubmitResult::Refused(_) => {
                // No flight exists; the wall keeps its rows,
                // the synchronous failure shape.
                self.products.list_state = CallState::Idle;
            }
        }
        let _ = self.remote_submit_work_get(
            RemoteKind::ProductsFolders,
            "products",
            "/v1/product-folders".to_string(),
        );
    }

    /// The products reads' fill-in (async P1-B): the list
    /// leg stamps and holds its rows, then chains the
    /// dispatched leg while org-online (or finishes with
    /// the local rows alone); the dispatched leg merges
    /// over the held rows and finishes. The folders leg is
    /// independent.
    pub(super) fn on_products_read_landed(&mut self, ev: RemoteEvent) {
        match ev.kind {
            RemoteKind::ProductsList => match ev.outcome {
                Ok(v) => {
                    let mut items = v["products"].as_array().cloned().unwrap_or_default();
                    // Stamp the rows this library itself served: an
                    // admin-origin row among them is a cached copy.
                    // (When the local library failed to open, the
                    // work call fell through to REST — then nothing
                    // here is a local copy and nothing may claim to
                    // be one.)
                    if self.local.is_some() {
                        for p in items.iter_mut() {
                            p["_local"] = json!(true);
                        }
                    }
                    self.products.list_partial = Some(items);
                    if self.org_online() {
                        match self.remote_submit_get(
                            RemoteKind::ProductsDispatched,
                            "products",
                            "/v1/products/dispatched".to_string(),
                        ) {
                            SubmitResult::Flight(_) => {}
                            SubmitResult::Gated(_) | SubmitResult::Refused(_) => {
                                self.finish_products_list();
                            }
                        }
                    } else {
                        self.finish_products_list();
                    }
                }
                Err(_) => {
                    self.products.list_state = CallState::Idle;
                    self.products.list_partial = None;
                    if self.products.stale {
                        self.reread_products();
                    }
                }
            },
            RemoteKind::ProductsDispatched => {
                // Merge the server-dispatched catalog into the
                // same wall (user ruling 2026-11-30: one wall, no
                // origin split). Rows the library already holds
                // win by id — they are the cached copies. Any
                // failure (offline, signed out, the enterprise
                // 产品下发 gate shut server-side) just leaves the
                // wall with what it has: the gate's hint lives in
                // settings, never as a prompt here.
                if let Ok(v) = ev.outcome {
                    if let Some(items) = self.products.list_partial.as_mut() {
                        let held: Vec<String> = items.iter().map(|p| s(p, "id")).collect();
                        for mut p in v["products"].as_array().cloned().unwrap_or_default() {
                            if held.contains(&s(&p, "id"))
                                || self.org_shadowed.contains(&s(&p, "id"))
                            {
                                continue;
                            }
                            // The dispatched payload carries the
                            // full materials; the wall row wants
                            // the counts the local list computes.
                            let mats = p["materials"].as_array().cloned().unwrap_or_default();
                            p["material_count"] = json!(mats.len());
                            let mut kinds = serde_json::Map::new();
                            for m in &mats {
                                let k = s(m, "kind");
                                let n = kinds.get(&k).and_then(|x| x.as_i64()).unwrap_or(0);
                                kinds.insert(k, json!(n + 1));
                            }
                            p["material_kinds"] = Value::Object(kinds);
                            p["_remote"] = json!(true);
                            items.push(p);
                        }
                    }
                }
                self.finish_products_list();
            }
            RemoteKind::ProductsFolders => {
                if let Ok(v) = ev.outcome {
                    let rows = v["folders"].as_array().cloned().unwrap_or_default();
                    self.products.folders = rows.clone();
                    // The shared folder tree reads
                    // self.folders (left-sidebar
                    // convergence, user ruling 2026-12-05):
                    // the product face's owner-filtered rows
                    // replace the products-scope slice of
                    // the shared list, so the tree and the
                    // wall groups see exactly the folders
                    // this user may see — in REST-fallback
                    // mode, where the generic folders face
                    // serves no products rows, this merge is
                    // the tree's only source.
                    self.folders.retain(|f| s(f, "scope") != "products");
                    self.folders.extend(rows);
                    self.folders_gen += 1;
                }
            }
            RemoteKind::ProductsDetail => {
                // The detail open's fill-in: land the payload
                // on the frame that asked for it (still
                // standing, still waiting), seeding the
                // header drafts; a failure retires the frame
                // (or unwedges it if covered) with the
                // synchronous open failure message.
                let pid = ev.res_key.clone();
                match ev.outcome {
                    Ok(detail) => {
                        for frame in self.products.stack.iter_mut() {
                            if let ProductsFrame::Detail(d) = frame {
                                if d.product_id == pid && d.open_in_flight {
                                    d.name_draft = s(&detail["product"], "name");
                                    d.intro_draft = s(&detail["product"], "intro");
                                    d.detail = detail;
                                    d.open_in_flight = false;
                                    break;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let mut retired = false;
                        let is_top = matches!(
                            self.products.stack.top(),
                            ProductsFrame::Detail(d)
                                if d.product_id == pid && d.open_in_flight
                        );
                        if is_top {
                            self.products.stack.pop();
                            retired = true;
                        } else {
                            for frame in self.products.stack.iter_mut() {
                                if let ProductsFrame::Detail(d) = frame {
                                    if d.product_id == pid && d.open_in_flight {
                                        d.open_in_flight = false;
                                        retired = true;
                                        break;
                                    }
                                }
                            }
                        }
                        if retired {
                            self.msg = format!("打开产品失败：{}", e.into_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Close out one products reread pass (async P1-B): the
    /// held rows become the wall's rows, the slot frees, and
    /// a `stale` re-armed mid-flight buys one more pass.
    fn finish_products_list(&mut self) {
        if let Some(items) = self.products.list_partial.take() {
            self.products.items = items;
        }
        self.products.list_state = CallState::Idle;
        if self.products.stale {
            self.reread_products();
        }
    }

    /// Cache a server-dispatched product (the showroom deck
    /// card's 缓存 posture, product form): fetch the full
    /// server payload and land it in the local library through
    /// the local cache route, so the product and its material
    /// rows open offline. The materials' targets keep their
    /// own posture — a referenced deck still follows the
    /// showroom cache, a PDF its path, a link its URL.
    pub(super) fn pd_cache_product(&mut self, id: &str, name: &str) {
        // Async P3: the read-then-cache chain rides two TM
        // flights (the detail GET, then the cache POST built
        // from it); the landings run in
        // `on_product_cache_landed` with the sync wording.
        match self.remote_submit_chain(
            RemoteKind::ProductCache,
            &format!("pd-cache:{id}"),
            CallReq::Rest {
                method: "GET".to_string(),
                path: format!("/v1/products/{id}"),
                body: None,
            },
        ) {
            SubmitResult::Flight(tok) => {
                self.pd_cache_ctx.insert(
                    tok,
                    PdCacheCtx {
                        id: id.to_string(),
                        name: name.to_string(),
                        stage: PdCacheStage::Detail,
                    },
                );
            }
            SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                self.msg = format!("缓存失败：{}", f.into_string());
            }
        }
    }

    /// Uncache: the cached copy deletes into the trash
    /// (2026-12-15, recoverable from the bin page); the
    /// dispatched product returns to reference-only.
    pub(super) fn pd_uncache_product(&mut self, id: &str, name: &str) {
        match self.call_work(
            "POST",
            "/v1/trash",
            Some(json!({ "kind": "product", "object_id": id })),
        ) {
            Ok(_) => {
                self.products.stale = true;
                self.trash.loaded = false;
                self.msg = format!("已取消缓存（副本在回收站可恢复）：{name}");
            }
            Err(e) => self.msg = format!("取消缓存失败：{e}"),
        }
    }

    /// Open one product's detail frame (the payload decides
    /// editability: local rows and the owner's own rows are
    /// editable, shared / dispatched rows read-only).
    pub(super) fn open_product_detail(&mut self, product_id: &str) {
        self.open_product_detail_mode(product_id, false);
    }

    /// The edit face's door (wall card right-click
    /// 编辑产品）.
    pub(super) fn open_product_detail_edit(&mut self, product_id: &str) {
        self.open_product_detail_mode(product_id, true);
    }

    fn open_product_detail_mode(&mut self, product_id: &str, detail_edit: bool) {
        // Async P1-B: the frame pushes at once with an
        // empty detail (its body renders the empty state)
        // and the read rides the TM; the fill-in lands the
        // payload and seeds the header drafts, or retires
        // the frame with the synchronous failure message.
        self.products
            .stack
            .push(ProductsFrame::Detail(ProductDetailState {
                product_id: product_id.to_string(),
                detail: json!({}),
                open_in_flight: true,
                detail_edit,
                name_draft: String::new(),
                intro_draft: String::new(),
                mat_tab: 0,
                pdf_title: String::new(),
                pdf_path: String::new(),
                link_title: String::new(),
                link_url: String::new(),
                confirm_delete_material: Vec::new(),
                confirm_delete_product: false,
                info_editing: false,
                add_mat_open: false,
                mat_selected: None,
                mat_multi: Vec::new(),
                mat_rects: std::collections::HashMap::new(),
                intro_open: None,
                photo_open: None,
                intro_title_draft: String::new(),
                intro_body_draft: String::new(),
                file_path: String::new(),
                file_title: String::new(),
                mat_folder_filter: None,
                mat_folder_scroll: None,
                mat_folder_collapsed: std::collections::HashSet::new(),
                folder_name_open: None,
                folder_name_draft: String::new(),
                mat_press: None,
                canonical_indexes: None,
                canonical_modules: None,
                published_showroom: None,
                canon_present: None,
                lang_canon_langs: Vec::new(),
                view_lang: None,
                lang_stand: String::new(),
                lang_src: None,
                lang_avail: None,
                lang_present: None,
                lang_results: Vec::new(),
                lang_pending: 0,
                lang_apply_seq: 0,
                lang_probe_started: false,
                customer_mode: false,
                customer_idx: 0,
                customer_lang_pending: None,
            }));
        match self.remote_submit_work_get(
            RemoteKind::ProductsDetail,
            product_id,
            format!("/v1/products/{product_id}"),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_products_read_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::ProductsDetail,
                    res_key: product_id.to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
            }
        }
    }

    /// The shared-card door for a product share (inbox /
    /// group space / library): land on the product page with
    /// the detail already pushed.
    pub(super) fn open_shared_product(&mut self, product_id: &str) {
        self.navigate_to(Page::Products);
        self.open_product_detail(product_id);
    }

    fn product_folder_name(&self, folder_id: &str) -> String {
        self.products
            .folders
            .iter()
            .find(|f| s(f, "id") == folder_id)
            .map(|f| s(f, "name"))
            .unwrap_or_default()
    }

    // ---------------- sidebar ----------------

    pub(super) fn pd_nav_body(&mut self, ui: &mut egui::Ui) {
        // No source rows (user ruling 2026-11-30): the wall
        // does not split 服务器下发 / 我的, and the enterprise
        // hint about 产品下发 lives only in the settings page's
        // enterprise section — the sidebar is search + the
        // folder tree, nothing else.
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.products.search)
                .hint_text(tr("搜索产品"))
                .desired_width(ui.available_width()),
        );
        ui.add_space(10.0);
        // Folder header row, in the folder-tree sidebars'
        // form (user ruling 2026-12-01): a weak 12px label
        // on the left and the create action at the row's
        // right end as the same FolderPlus icon button the
        // page board uses — not a text small_button. The
        // page header's second button （同步服务器目录） has
        // no product counterpart: product folders are
        // per-user property served by the owner-filtered
        // product face, outside the folder-sync system, so
        // there is nothing to sync from here. The label
        // keeps the product domain's own word 文件夹.
        // Creation itself opens the shared folder editor
        // (sr_new_folder): the tree below renders the
        // editor row, exactly as in every other tree.
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(tr("文件夹"))
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.small_icon_button(ui, ChromeIcon::FolderPlus, tr("新建文件夹")) {
                    self.sr_new_folder("products");
                }
            });
        });
        ui.add_space(2.0);
        // The shared folder tree (left-sidebar convergence,
        // user ruling 2026-12-05): product folders live in
        // the shared folders table under the products scope
        // now, so the tree is the one implementation every
        // domain uses — nesting, rename / note / color
        // menus, drag, collapse and the dual-state gestures
        // included; the product tree's own hand-written
        // rows (flat rows with counts, an inline create
        // form, a delete button under the tree) are gone,
        // and folder deletion runs through the tree's
        // shared delete dialog (products are lifted /
        // unfiled, never deleted with a folder). The
        // landing runs through the shared outlet.
        let mut sel = self.products.folder_sel.clone();
        let anchor = self.products.folder_filter.clone();
        let gestures = self.folder_tree(ui, &mut sel, true, "products", anchor.as_deref());
        self.tree_click_landing(TreeDomain::Products, &gestures, sel);
        // 产品参数库入口（#108，我方新增 2026-12-19）：
        // 左栏文件夹树下方的整行按钮，跳参数库页维护
        // 参数实体与绑定记录；返回走底栏最右返回产品。
        ui.add_space(14.0);
        if btn_default(ui, tr("产品参数库")).clicked() {
            self.open_params_page();
        }
    }

    // ---------------- body ----------------

    pub(super) fn pd_main_body(&mut self, ui: &mut egui::Ui) {
        if self.products.stale {
            self.reread_products();
        }
        // Language probe trigger: once per detail load,
        // after the open read has landed (the deck face
        // probes on open the same way).
        let want_probe = matches!(
            self.products.stack.top(),
            ProductsFrame::Detail(d)
                if !d.open_in_flight
                    && d.detail.get("product").is_some_and(|p| p.is_object())
                    && !d.lang_probe_started
        );
        if want_probe {
            self.probe_product_lang();
        }
        if matches!(self.products.stack.top(), ProductsFrame::Detail(_)) {
            body_frame().show(ui, |ui| {
                // Frame-state take-out (the NavStack discipline):
                // render the taken frame, then swap it back or
                // pop it when its back action fired.
                let frame = self.products.stack.replace_top(ProductsFrame::Wall);
                if let ProductsFrame::Detail(mut st) = frame {
                    if self.pd_detail(ui, &mut st) {
                        self.products.stack.pop();
                    } else {
                        let pending = st.customer_lang_pending.clone();
                        self.products.stack.replace_top(ProductsFrame::Detail(st));
                        if let Some(target) = pending {
                            if let ProductsFrame::Detail(d) =
                                self.products.stack.top_mut()
                            {
                                d.customer_lang_pending = None;
                            }
                            self.pd_lang_switch(target);
                        }
                    }
                }
            });
        } else {
            // The wall takes the #20 index wall's posture
            // (user ruling 2026-12-12: 做 #40 参照索引页):
            // no body_frame, no title bar — pd_wall carries
            // the uniform 20px frame itself and the wall
            // starts straight at its folder sections.
            self.pd_wall(ui);
        }
        // The wall delete's standard confirm stands on this
        // face (line XT-6, gap G10): the bottom bar armed
        // it, the face renders and answers it.
        self.products_wall_delete_confirm_ui(ui);
    }

    /// The product wall's delete confirmation (line XT-6,
    /// gap G10): the bottom bar's product_wall targets arm
    /// `wall_delete_confirm` (deck_bar/delete.rs) and this
    /// face renders the US standard confirm — one product
    /// named, several confirmed in one merged sentence.
    /// Only the confirmed answer runs the deletes, through
    /// the detail face's own route; successes shed their
    /// selection and mark the list stale.
    fn products_wall_delete_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(pending) = self.products.wall_delete_confirm.clone() else {
            return;
        };
        let (title, body) = if pending.len() == 1 {
            (
                tr("删除产品"),
                format!(
                    "{}「{}」{}",
                    tr("产品"),
                    pending[0].1,
                    tr("将被删除（本地副本进回收站可恢复；下发产品按权限下架或只从自己列表移除）。")
                ),
            )
        } else {
            let names = pending
                .iter()
                .map(|(_, n)| format!("「{n}」"))
                .collect::<Vec<_>>()
                .join("、");
            (
                tr("删除产品"),
                format!(
                    "{} {} {}（{}）{}",
                    tr("选中的"),
                    pending.len(),
                    tr("个产品"),
                    names,
                    tr("将被删除（本地副本进回收站可恢复；下发产品按权限下架或只从自己列表移除）。")
                ),
            )
        };
        let outcome = crate::modal_kit::confirm(
            ui.ctx(),
            egui::Id::new("products_wall_delete_confirm"),
            crate::modal_kit::ConfirmSpec::danger(&title, &body, &tr("删除")),
        );
        use crate::modal_kit::ConfirmOutcome;
        match outcome {
            ConfirmOutcome::Pending => {}
            ConfirmOutcome::Cancelled | ConfirmOutcome::Alt => {
                self.products.wall_delete_confirm = None;
            }
            ConfirmOutcome::Confirmed => {
                self.products.wall_delete_confirm = None;
                // Result families, worded separately: a
                // takedown is not a trash move and an
                // own-list removal deletes nothing.
                let mut down: Vec<String> = Vec::new();
                let mut removed: Vec<String> = Vec::new();
                let mut trashed = 0usize;
                let mut failures: Vec<String> = Vec::new();
                for (id, name) in &pending {
                    // The organization model (2026-12-15),
                    // one shared verdict
                    // (`can_takedown_admin_product`): an
                    // admin-dispatched product, cached or
                    // not — the admin (super) deletes as
                    // takedown (shelf off, whole org;
                    // cached copies stand, this machine's
                    // included), an employee deletes only
                    // their own landing (uncached: own-list
                    // shadow; cached: the copy into the
                    // trash, shadowed so the dispatched
                    // entry does not resurface uncached).
                    // A personal local copy trashes; a
                    // personal server row keeps its route.
                    // The wall row is the record; a detail
                    // opened outside the wall (a share)
                    // reads its own product row instead.
                    let item = self
                        .products
                        .items
                        .iter()
                        .find(|p| s(p, "id") == *id)
                        .cloned()
                        .or_else(|| match self.products.stack.top() {
                            ProductsFrame::Detail(st)
                                if st.product_id == *id =>
                            {
                                let mut p = st.detail["product"].clone();
                                if st.detail["local"] == true {
                                    p["_local"] = json!(true);
                                }
                                Some(p)
                            }
                            _ => None,
                        });
                    let admin_origin = item
                        .as_ref()
                        .is_some_and(|p| s(p, "origin") == "admin");
                    let local = item
                        .as_ref()
                        .is_some_and(|p| p["_local"].as_bool() == Some(true));
                    let mut family = "trash";
                    let result = if admin_origin
                        && self.can_takedown_admin_product()
                    {
                        family = "down";
                        if self.org_online() {
                            self.call(
                                "POST",
                                &format!("/v1/admin/products/{id}/shelf"),
                                Some(json!({ "on": false })),
                            )
                            .map(|_| ())
                        } else {
                            Err("下架需要连接组织服务器".to_string())
                        }
                    } else if admin_origin && !local {
                        family = "removed";
                        self.org_shadow_add(id);
                        self.products.items.retain(|p| s(p, "id") != *id);
                        Ok(())
                    } else if local {
                        let r = self
                            .call_work(
                                "POST",
                                "/v1/trash",
                                Some(json!({
                                    "kind": "product",
                                    "object_id": id,
                                })),
                            )
                            .map(|_| ());
                        if r.is_ok() && admin_origin {
                            self.org_shadow_add(id);
                        }
                        r
                    } else {
                        self.call_work(
                            "POST",
                            &format!("/v1/products/{id}/delete"),
                            Some(json!({})),
                        )
                        .map(|_| ())
                    };
                    match result {
                        Ok(_) => {
                            match family {
                                "down" => down.push(name.clone()),
                                "removed" => removed.push(name.clone()),
                                _ => trashed += 1,
                            }
                            self.products.multi.retain(|m| m != id);
                            if self.products.selected.as_deref()
                                == Some(id.as_str())
                            {
                                self.products.selected = None;
                            }
                            self.trash.loaded = false;
                        }
                        Err(e) => {
                            failures.push(format!("「{name}」：{e}"));
                        }
                    }
                }
                let ok = down.len() + removed.len() + trashed;
                // A detail frame whose product just went
                // away closes to the wall.
                if ok > 0 {
                    let close_detail = match self.products.stack.top() {
                        ProductsFrame::Detail(st) => pending
                            .iter()
                            .any(|(id, _)| id == &st.product_id),
                        _ => false,
                    };
                    if close_detail {
                        self.products.stack.pop();
                    }
                }
                if ok > 0 {
                    self.products.stale = true;
                }
                let mut lines: Vec<String> = Vec::new();
                match down.len() {
                    0 => {}
                    1 => lines.push(format!(
                        "已下架「{}」（全组织不再下发，本地已缓存副本不受影响）",
                        down[0]
                    )),
                    n => lines.push(format!(
                        "已下架 {n} 个产品（全组织不再下发，本地已缓存副本不受影响）"
                    )),
                }
                match removed.len() {
                    0 => {}
                    1 => lines.push(format!("已从列表移除「{}」", removed[0])),
                    n => lines.push(format!("已从列表移除 {n} 个产品")),
                }
                if trashed == 1 && down.is_empty() && removed.is_empty() {
                    lines.push(craft_i18n::fmt(
                        tr("「{name}」已删除"),
                        &[("name", pending[0].1.as_str())],
                    ));
                } else if trashed > 0 {
                    lines.push(craft_i18n::fmt(
                        tr("已删除 {n} 个产品"),
                        &[("n", &trashed.to_string())],
                    ));
                }
                if !failures.is_empty() {
                    lines.push(format!(
                        "{}：{}",
                        tr("未能删除"),
                        failures.join("；")
                    ));
                }
                if !lines.is_empty() {
                    self.say(lines.join("；"));
                }
            }
        }
    }

    /// Whether a product row's wall order is this
    /// client's own data to rewrite (tail line A): an own
    /// or cached product's sort column is ours; a
    /// dispatched (admin) or another member's product is
    /// read-only here -- its catalog order belongs to the
    /// admin / owner, so dragging it reseats only this
    /// client's personal seat list (products:personal),
    /// the read-only-list landing reorder.rs already
    /// defines. The card's initiation and the wall's
    /// landing read this one predicate.
    fn pd_order_editable(&self, p: &Value) -> bool {
        s(p, "origin") != "admin"
            && (p["_local"].as_bool().unwrap_or(false)
                || s(p, "owner_id") == self.my_id)
    }

    fn pd_filtered_items(&self) -> Vec<Value> {
        let q = self.products.search.trim().to_string();
        // The filter anchor narrows the list (dual-state
        // tree, user ruling 2026-12-04); the plain
        // selection no longer does. Over the shared folders
        // table the anchor narrows by its subtree — the
        // anchor folder's own products plus every
        // descendant folder's, the caliber the other walls'
        // anchors already narrow by (product folders were
        // flat when this filter was written, so the subtree
        // was the folder itself).
        let anchor_set = match &self.products.folder_filter {
            Some(fid) if !fid.is_empty() => {
                Some(self.folder_subtree_set("products", fid))
            }
            _ => None,
        };
        let items: Vec<Value> = self
            .products
            .items
            .iter()
            .filter(|p| match &self.products.folder_filter {
                None => true,
                Some(fid) if fid.is_empty() => p["folder_id"].is_null(),
                Some(_) => anchor_set
                    .as_ref()
                    .is_some_and(|set| set.contains(&s(p, "folder_id"))),
            })
            // Borrowed fields (perf line P5): the sidebar
            // search re-filters on every keystroke/frame;
            // the match caliber (case-sensitive substring)
            // is unchanged.
            .filter(|p| {
                q.is_empty()
                    || p.get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .contains(&q)
                    || p.get("intro")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .contains(&q)
            })
            .cloned()
            .collect();
        // The personal seat overlay (tail line A): a
        // dispatched / read-only product's drag reseats
        // this client's view order only, so the wall
        // presents the seat list over the catalog order.
        // Own-product drops write the sort column AND the
        // same seats (pd_wall), so the overlay never
        // fights the sort it mirrors.
        self.apply_personal_seats("products:personal", items, |p| s(p, "id"))
    }

    /// The products-scope folders in the shared tree's
    /// display order (depth-first by the parent chain,
    /// siblings by sort), each with its tree depth — the
    /// wall's group order (left-sidebar convergence, user
    /// ruling 2026-12-05). The rows come from self.folders,
    /// where the local folder list and the product face's
    /// merge both land them.
    fn pd_folder_walk(&self) -> Vec<(String, String, String, usize)> {
        let mut folders: Vec<Value> = self
            .folders
            .iter()
            .filter(|f| s(f, "scope") == "products")
            .cloned()
            .collect();
        folders.sort_by_key(|f| i(f, "sort"));
        let ordered = crate::index_controls::folder_walk_order(&folders);
        // The group header's label is the folder's
        // ancestor chain (一级/二级), the #20 wall's
        // caliber through the shared helper — not the
        // folder's bare name.
        let priority = self.lang_priority_codes();
        ordered
            .iter()
            .map(|f| {
                (
                    s(f, "id"),
                    crate::index_controls::folder_chain_label(&self.folders, f, &priority),
                    s(f, "note"),
                    crate::index_controls::folder_depth_of(&folders, f),
                )
            })
            .collect()
    }

    fn pd_wall(&mut self, ui: &mut egui::Ui) {
        // The card drag's housekeeping (line B): the
        // shared gate; Escape aborts an armed drag; the
        // release frame keeps the seat for the resolve
        // below, the frame after clears the unresolved.
        card_drag_housekeep(ui, &mut self.products.drag_press);
        if matches!(&self.products.drag_press, Some(p) if p.armed())
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.products.drag_press = None;
        }
        if !ui.input(|i| i.pointer.primary_down() || i.pointer.any_released()) {
            self.products.drag_press = None;
        }
        self.products.frame_rects.clear();
        // The sidebar click's one-shot scroll landing
        // (the unified outlet, user ruling 2026-12-05),
        // spent on the matching group inside the scroll
        // area below, in the shared idiom.
        let scroll_target = self.products.folder_scroll.take();
        // Wall language-follow (user ruling 2026-12-04):
        // fill any cover this preference has not
        // resolved yet — the cache is keyed by (product,
        // language), so a preference change re-resolves
        // on the next render instead of serving a stale
        // cover (the index wall's cover discipline).
        if self.local.is_some() {
            let pref = self.pref_lang();
            let missing: Vec<Value> = self
                .products
                .items
                .iter()
                .filter(|p| {
                    !s(p, "cover_ref").is_empty()
                        && !self.pd_covers.contains_key(&(s(p, "id"), pref.clone()))
                })
                .cloned()
                .collect();
            for p in missing {
                self.pd_ensure_cover_blob(&s(&p, "id"), &s(&p, "cover_ref"));
                let resolved = self.pd_cover_resolve(&p);
                self.pd_covers.insert((s(&p, "id"), pref.clone()), resolved);
            }
        }
        let items = self.pd_filtered_items();
        // Prune the gesture rects of products that left
        // the list (line XF).
        self.products
            .card_rects
            .retain(|id, _| items.iter().any(|p| s(p, "id") == *id));
        let order: Vec<String> = items.iter().map(|p| s(p, "id")).collect();
        // Folder-grouped flow (user ruling 2026-12-01), in
        // the #20 index wall's form (user ruling
        // 2026-12-12: 做 #40 参照索引页 — the 「产品 N 个
        // 产品」 title row is gone, the wall starts
        // straight at its folder sections inside the
        // uniform 20px frame): each folder's products
        // render as one block under its group header,
        // empty folders head a section too and carry the
        // empty-folder placeholder, and the unfiled
        // products open the wall under the shared
        // 「未分组」 header (the sidebar tree's seat — user
        // ruling 2026-12-12; the product domain's word for
        // the folder-less seat, kept). A folder anchor
        // shows its subtree's folders as one block each
        // (the #30 filter caliber, empty ones included,
        // placeholder suppressed under the anchor as on
        // #20), and the 未分组 anchor shows that same
        // header over its group alone. Under the
        // dual-state tree (user ruling 2026-12-04) the
        // grouping keys on the filter anchor, not the
        // selection — the selection stays the create
        // target only. A product whose folder_id points
        // at a folder the list no longer holds joins the
        // unfiled group, so the unfiltered wall never
        // drops a card the flat grid showed. Each group
        // carries its folder id (None for the unfiled
        // group), its note and its tree depth, so the
        // scroll landing can find its group and the
        // shared header can draw it.
        let walk = self.pd_folder_walk();
        // The three filter shapes over the one sectioning
        // body (convergence batch 4): unfiltered, the
        // unfiled group alone, or the anchor subtree's
        // sections with everything else dropped.
        let (heads, dangling, admit_root): (
            Vec<crate::index_controls::FolderSection>,
            crate::index_controls::DanglingFolders,
            bool,
        ) = match &self.products.folder_filter {
            None => (
                walk.iter()
                    .map(|(fid, name, note, depth)| {
                        crate::index_controls::FolderSection {
                            key: fid.clone(),
                            label: name.clone(),
                            note: Some(note.clone()),
                            depth: *depth,
                            rows: Vec::new(),
                        }
                    })
                    .collect(),
                crate::index_controls::DanglingFolders::MergeRoot,
                true,
            ),
            Some(fid) if fid.is_empty() => (
                Vec::new(),
                crate::index_controls::DanglingFolders::MergeRoot,
                true,
            ),
            Some(fid) => {
                let set = self.folder_subtree_set("products", fid);
                (
                    walk.iter()
                        .filter(|(id, _, _, _)| set.contains(id))
                        .map(|(id, name, note, depth)| {
                            crate::index_controls::FolderSection {
                                key: id.clone(),
                                label: name.clone(),
                                note: Some(note.clone()),
                                depth: *depth,
                                rows: Vec::new(),
                            }
                        })
                        .collect(),
                    crate::index_controls::DanglingFolders::Drop,
                    false,
                )
            }
        };
        let mut groups: Vec<(
            Option<String>,
            Option<String>,
            Option<String>,
            usize,
            Vec<Value>,
        )> = crate::index_controls::folder_sections(
            &items,
            heads,
            &crate::index_controls::FolderSectionSpec {
                root_key: "",
                root_label: tr("未分组"),
                admit_empty: true,
                admit_root,
                dangling,
            },
            |p| s(p, "folder_id"),
            |_| (String::new(), None, 0),
            |_| {},
        )
        .into_iter()
        .map(|sec| {
            (
                if sec.key.is_empty() {
                    None
                } else {
                    Some(sec.key)
                },
                Some(sec.label),
                sec.note,
                sec.depth,
                sec.rows,
            )
        })
        .collect();
        // The unfiled group heads the wall only while it
        // holds products; under an armed drag it stands
        // even empty, so the folder-less seat is a
        // landing like any empty folder (the cross-folder
        // caliber) — the filter anchor's subtree keeps
        // narrowing it away.
        if self.products.folder_filter.is_none()
            && matches!(&self.products.drag_press, Some(seat) if seat.armed())
            && !groups.iter().any(|(gfid, _, _, _, _)| gfid.is_none())
        {
            groups.insert(
                0,
                (None, Some(tr("未分组").to_string()), None, 0, Vec::new()),
            );
        }
        // The empty-folder placeholder's create intent,
        // spent after the render (the #20 discipline: the
        // intent seats the create form's folder, which
        // does not belong inside the scroll render).
        let mut empty_new: Option<String> = None;
        // The wall's content margin (the #20 posture):
        // the folder sections scroll inside a uniform
        // 20px frame, so the group headers, the card
        // grid and the empty-folder placeholders never
        // touch the page edges. The create form, when
        // open, stands at the frame's head above the
        // sections — its one seat, as before.
        egui::Frame::new()
            .inner_margin(egui::Margin::same(20))
            .show(ui, |ui| {
                if self.products.create_open {
                    self.pd_create_form(ui);
                    ui.add_space(12.0);
                }
                // Wall width measured outside the scroll
                // area (the #30 wrap discipline,
                // 2026-12-11): inside, available_width can
                // ratchet wider than the screen and the
                // grid stops wrapping; the count reads
                // this width and the content is pinned to
                // it.
                let wall_w = ui.available_width().max(1.0);
                egui::ScrollArea::vertical()
                    .id_salt("products-wall")
                    // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_max_width(wall_w);
                        let (columns, width) =
                            card_grid(wall_w);
                        if matches!(scroll_target, Some(None)) {
                            ui.scroll_to_cursor(Some(egui::Align::TOP));
                        }
                        if groups.is_empty() {
                            // The #20 empty line: a filter or
                            // search that admits nothing says
                            // so; a truly empty wall keeps
                            // the create guidance (the
                            // toolbar / sidebar 新建产品
                            // seats are this face's create
                            // entries).
                            if self.products.folder_filter.is_some()
                                || !self.products.search.trim().is_empty()
                            {
                                empty_note(ui, tr("当前筛选下没有产品"));
                            } else {
                                empty_note(
                                    ui,
                                    tr("暂无产品。点「新建产品」创建第一个产品。"),
                                );
                            }
                        }
                        // The cross-folder drag seat (user
                        // report 2026-12-24, the #20 / #30
                        // caliber): the placeholder carries
                        // its target folder, the source
                        // group collapses and the target
                        // group opens the slots, empty
                        // groups and the unfiled group land
                        // too. A batch carrying a product
                        // whose folder is not ours to rewrite
                        // (pd_order_editable — a dispatched
                        // or another member's product) never
                        // re-files: its landing stays inside
                        // the batch's common folder and
                        // reseats only the personal seat
                        // list, the standing all-editable
                        // split read as a landing filter —
                        // the placeholder never promises a
                        // folder the drop cannot write. A
                        // spanning batch with such a card
                        // has no common folder and no wall
                        // landing.
                        let dragged: Vec<String> = self
                            .products
                            .drag_press
                            .as_ref()
                            .filter(|seat| seat.armed())
                            .map(|seat| seat.ids.clone())
                            .unwrap_or_default();
                        let drag_armed = !dragged.is_empty();
                        let group_id_list: Vec<(Option<String>, Vec<String>)> =
                            groups
                                .iter()
                                .map(|(gfid, _, _, _, group)| {
                                    (
                                        gfid.clone(),
                                        group
                                            .iter()
                                            .map(|p| s(p, "id"))
                                            .collect(),
                                    )
                                })
                                .collect();
                        let all_editable = dragged.iter().all(|id| {
                            self.products
                                .items
                                .iter()
                                .find(|p| s(p, "id") == *id)
                                .is_some_and(|p| self.pd_order_editable(p))
                        });
                        let common_folder: Option<Option<String>> = {
                            let homes: Vec<&Option<String>> = group_id_list
                                .iter()
                                .filter(|(_, ids)| {
                                    ids.iter()
                                        .any(|id| dragged.contains(id))
                                })
                                .map(|(folder, _)| folder)
                                .collect();
                            if homes.len() == 1
                                && dragged.iter().all(|id| {
                                    group_id_list.iter().any(|(_, ids)| {
                                        ids.contains(id)
                                    })
                                })
                            {
                                Some(homes[0].clone())
                            } else {
                                None
                            }
                        };
                        let drag_frame = if drag_armed {
                            pd_drag_wall_begin(
                                ui,
                                "products-wall",
                                &dragged,
                                &group_id_list,
                                |folder| {
                                    group_id_list
                                        .iter()
                                        .any(|(f, _)| f == folder)
                                        && (all_editable
                                            || common_folder.as_ref()
                                                == Some(folder))
                                },
                            )
                        } else {
                            pd_drag_wall_idle(ui, "products-wall");
                            PdDragWallFrame::default()
                        };
                        // S4 seam geometry beside the render,
                        // and the drag candidate's geometry
                        // for the next frame (staying cards,
                        // section blocks, placeholder slots).
                        let mut seam_cards: Vec<(String, Option<String>, egui::Rect)> =
                            Vec::new();
                        let mut seam_blocks: Vec<(Option<String>, egui::Rect)> = Vec::new();
                        let mut seam_empty: Vec<(Option<String>, egui::Rect)> = Vec::new();
                        let mut placeholder_rects: Vec<egui::Rect> = Vec::new();
                        for (gi, (gfid, name, note, depth, group)) in
                            groups.iter().enumerate()
                        {
                            let mut sec_top: Option<f32> = None;
                            let mut sec_left = 0.0f32;
                            let mut sec_right = 0.0f32;
                            let mut sec_bottom = 0.0f32;
                            if gi > 0 {
                                // 8 here plus the 4 after
                                // each section totals the
                                // walls' 12px block gap (the
                                // #20 spacing).
                                ui.add_space(8.0);
                            }
                            if let Some(name) = name {
                                // The shared group header
                                // (user ruling 2026-12-05):
                                // the folder's ancestor
                                // chain, its note beside
                                // it, then the full-width
                                // rule — the one form every
                                // wall shares.
                                let hdr =
                                    group_header(ui, name, note.as_deref(), *depth, |_| {});
                                sec_top = Some(hdr.top());
                                sec_left = hdr.left();
                                sec_right = hdr.right();
                                sec_bottom = hdr.bottom();
                                // The click's landing: this
                                // group is the one the
                                // sidebar click named — a
                                // folder group by its
                                // folder id, the unfiled
                                // group (no folder id) by
                                // the sentinel's empty id,
                                // landing on its header
                                // like a folder block's.
                                if matches!(&scroll_target, Some(Some(want))
                                    if Some(want) == gfid.as_ref()
                                        || (gfid.is_none() && want.is_empty()))
                                {
                                    ui.scroll_to_rect(hdr, Some(egui::Align::TOP));
                                }
                            }
                            // An empty real folder's
                            // placeholder (the #20 form):
                            // the shared placeholder card
                            // carrying this folder's create
                            // entry — 新建产品 alone, the
                            // product face has no import
                            // seat. Only the standing
                            // grouped list shows it: never
                            // under a filter anchor, never
                            // while a search narrows the
                            // list (a folder whose
                            // products the search hid is
                            // not empty), never for the
                            // unfiled group, and never
                            // while the drag seat stands in
                            // this group (the placeholder
                            // slots are its face then).
                            if self.products.folder_filter.is_none()
                                && self.products.search.trim().is_empty()
                                && gfid.is_some()
                                && group.is_empty()
                                && !matches!(&drag_frame.shown, Some((f, _)) if f == gfid)
                            {
                                let (_rect, want_new, _want_import) =
                                    empty_placeholder_card(
                                        ui,
                                        wall_w,
                                        tr("新建产品"),
                                        None,
                                    );
                                seam_empty.push((gfid.clone(), _rect));
                                sec_bottom = sec_bottom.max(_rect.bottom());
                                if want_new {
                                    empty_new = gfid.clone();
                                }
                            }
                            // The 12px grid spacing is
                            // scoped to the grid (the #20
                            // posture): the group header
                            // above and the section gap
                            // below keep the list's
                            // standing spacing.
                            let prev_spacing = ui.spacing().item_spacing;
                            ui.spacing_mut().item_spacing = egui::Vec2::splat(CARD_GAP);
                            let slots = pd_drag_slots(
                                group,
                                &dragged,
                                drag_frame.shown.as_ref(),
                                gfid,
                            );
                            let card_h = card_height(width);
                            for row in slots.chunks(columns.max(1)) {
                                ui.horizontal_top(|ui| {
                                    for slot in row {
                                        match slot {
                                            Some(prod) => {
                                                let card_id = s(prod, "id");
                                                let rect =
                                                    if drag_frame.shown.is_some() {
                                                        let this = &mut *self;
                                                        let (rect, _) =
                                                            dragfloat_slot(
                                                                ui,
                                                                egui::vec2(
                                                                    width, card_h,
                                                                ),
                                                                &card_id,
                                                                |ui| {
                                                                    this.pd_product_card(
                                                                        ui, prod,
                                                                        width,
                                                                        &order,
                                                                    )
                                                                },
                                                            );
                                                        this.products
                                                            .frame_rects
                                                            .push(rect);
                                                        rect
                                                    } else {
                                                        self.pd_product_card(
                                                            ui, prod, width,
                                                            &order,
                                                        );
                                                        self.products
                                                            .frame_rects
                                                            .last()
                                                            .copied()
                                                            .unwrap_or(
                                                                egui::Rect::NOTHING,
                                                            )
                                                    };
                                                seam_cards.push((
                                                    card_id,
                                                    gfid.clone(),
                                                    rect,
                                                ));
                                                sec_bottom =
                                                    sec_bottom.max(rect.bottom());
                                                if sec_top.is_none() {
                                                    sec_top = Some(rect.top());
                                                    sec_left = rect.left();
                                                    sec_right = rect.right();
                                                }
                                            }
                                            None => {
                                                let rect =
                                                    dragfloat_placeholder_slot(
                                                        ui,
                                                        egui::vec2(
                                                            width, card_h,
                                                        ),
                                                    );
                                                self.products
                                                    .frame_rects
                                                    .push(rect);
                                                placeholder_rects.push(rect);
                                                sec_bottom =
                                                    sec_bottom.max(rect.bottom());
                                                if sec_top.is_none() {
                                                    sec_top = Some(rect.top());
                                                    sec_left = rect.left();
                                                    sec_right = rect.right();
                                                }
                                            }
                                        }
                                    }
                                });
                            }
                            ui.spacing_mut().item_spacing = prev_spacing;
                            if let Some(top) = sec_top {
                                seam_blocks.push((
                                    gfid.clone(),
                                    egui::Rect::from_min_max(
                                        egui::pos2(sec_left, top),
                                        egui::pos2(sec_right, sec_bottom),
                                    ),
                                ));
                            }
                        }
                        pd_drag_wall_geometry(
                            ui,
                            "products-wall",
                            seam_cards.clone(),
                            seam_blocks.clone(),
                            placeholder_rects,
                        );
                        // The insertion-seam seat (S4
                        // partitioned seat): gap click
                        // locates, hover previews, empty
                        // folders seat their append seam.
                        // List identity for the paste
                        // dispatch (S3): Other +
                        // "product-wall:{folder_id}" (bare
                        // prefix = 未分组; identity never
                        // depends on a card).
                        let seam_cfg = PartitionedSeamConfig {
                            kind: crate::page_ref_state::WorkspaceKind::Other,
                            key_prefix: "product-wall:".to_string(),
                            fallback: None,
                        };
                        let seam_located = !drag_armed
                            && partitioned_seam_seat(
                                ui,
                                &seam_cards,
                                &seam_blocks,
                                &seam_empty,
                                &seam_cfg,
                                &mut self.page_ref.target,
                            );
                        // The card drag's landing: the seat
                        // the placeholder showed, landed as
                        // (folder, before) — re-file first
                        // through the detail edit face's
                        // PATCH channel, then seat in the
                        // flat sort order (the sort column's
                        // semantics are unchanged: seating
                        // in front of a target-group card,
                        // or at the list end for a group
                        // append, is last-or-before within
                        // that group once the folder is
                        // written). The folder write stands
                        // even when the flat order does not
                        // move (the batch already stood in
                        // front of the target seat).
                        if let Some(seat) =
                            self.products.drag_press.clone().filter(|s| s.armed())
                        {
                            self.pd_paint_product_float(ui, &seat);
                            if let Some((folder, before)) =
                                drag_frame.drop.clone()
                            {
                                // The full display order
                                // (personal seats over the
                                // catalog order), so the
                                // landing seats against
                                // what the wall shows.
                                let current: Vec<String> = self
                                    .apply_personal_seats(
                                        "products:personal",
                                        self.products.items.clone(),
                                        |p| s(p, "id"),
                                    )
                                    .iter()
                                    .map(|p| s(p, "id"))
                                    .collect();
                                if all_editable {
                                    let target =
                                        folder.clone().unwrap_or_default();
                                    let mut patched = false;
                                    let mut failure: Option<String> = None;
                                    for id in &seat.ids {
                                        let cur = self
                                            .products
                                            .items
                                            .iter()
                                            .find(|p| s(p, "id") == *id)
                                            .map(|p| s(p, "folder_id"))
                                            .unwrap_or_default();
                                        if cur == target {
                                            continue;
                                        }
                                        let body = match &folder {
                                            Some(fid) => {
                                                json!({ "folder_id": fid })
                                            }
                                            None => json!({
                                                "folder_id": Value::Null
                                            }),
                                        };
                                        match self.call_work(
                                            "PATCH",
                                            &format!("/v1/products/{id}"),
                                            Some(body),
                                        ) {
                                            Ok(_) => patched = true,
                                            Err(e) => {
                                                failure = Some(e);
                                                break;
                                            }
                                        }
                                    }
                                    if let Some(e) = failure {
                                        // Cards already re-filed
                                        // stand; the seat write
                                        // does not run on a
                                        // half-moved batch.
                                        self.products.stale = true;
                                        self.msg =
                                            format!("移动产品失败：{e}");
                                    } else {
                                        let reseat = reorder_next(
                                            &current,
                                            &seat.ids,
                                            before.as_deref(),
                                        )
                                        .is_some();
                                        let ok = self.reorder(
                                            "products",
                                            &current,
                                            &seat.ids,
                                            before.as_deref(),
                                        );
                                        if ok {
                                            // Mirror the same
                                            // landing into the
                                            // personal seats so
                                            // the overlay and
                                            // the sort agree.
                                            self.reorder(
                                                "products:personal",
                                                &current,
                                                &seat.ids,
                                                before.as_deref(),
                                            );
                                        }
                                        if patched {
                                            self.products.stale = true;
                                        }
                                        if reseat && !ok {
                                            // The reorder's own
                                            // failure message
                                            // stands.
                                        } else if patched || ok {
                                            self.msg = format!(
                                                "已移动 {} 个产品",
                                                seat.ids.len()
                                            );
                                        }
                                    }
                                } else if self.reorder(
                                    "products:personal",
                                    &current,
                                    &seat.ids,
                                    before.as_deref(),
                                ) {
                                    // Read-only data: the
                                    // personal seat list only,
                                    // the folder never writes
                                    // (the landing filter kept
                                    // the seat in the common
                                    // folder).
                                    self.msg = format!(
                                        "已移动 {} 个产品",
                                        seat.ids.len()
                                    );
                                }
                            }
                        }
                        if seam_located {
                            clear_wall_selection(
                                ui,
                                &mut self.products.selected,
                                &mut self.products.multi,
                            );
                        } else if !drag_armed && blank_click_clear(ui, &self.products.frame_rects) {
                            clear_wall_selection(
                                ui,
                                &mut self.products.selected,
                                &mut self.products.multi,
                            );
                            self.page_ref.target.clear();
                        }
                    });
            });
        if let Some(fid) = empty_new {
            // Seat the create form in this folder (the
            // form reads folder_sel as its landing) and
            // open it at the wall's head.
            self.products.folder_sel = Some(fid);
            self.products.create_open = true;
        }
    }

    /// Pick a product cover image file and land its
    /// bytes in the local blob store (user ruling
    /// 2026-12-13): returns the cover_ref `img:<hash>`
    /// form. The pick is validated by decoding its
    /// header before anything is stored, so a non-image
    /// file never becomes a cover. The bytes ride along
    /// (line T4): a server-held product's image uploads
    /// through the cover channel and distributes to
    /// members by the same content hash.
    pub(crate) fn pd_pick_cover_image(&mut self) -> Option<(String, Vec<u8>)> {
        let path = rfd::FileDialog::new()
            .add_filter(tr("图片"), &["png", "jpg", "jpeg", "webp"])
            .pick_file()?;
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.msg = format!("读取图片失败：{e}");
                return None;
            }
        };
        let dims = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok());
        match dims {
            Some((w, h)) if (w as u64) * (h as u64) <= 100_000_000 => {}
            _ => {
                self.msg = "所选文件不是可用的图片".into();
                return None;
            }
        }
        let Some(local) = self.local.clone() else {
            self.msg = "本地库未打开，无法保存产品图片".into();
            return None;
        };
        match local.file_put(&bytes) {
            Ok(hash) => Some((format!("img:{hash}"), bytes)),
            Err(e) => {
                self.msg = format!("保存产品图片失败：{e}");
                None
            }
        }
    }

    /// Write one product's cover_ref (set or clear with
    /// the empty string) through the standing PATCH
    /// channel; the wall re-reads on success.
    fn pd_set_cover(&mut self, pid: &str, cover_ref: &str) -> bool {
        match self.call_work(
            "PATCH",
            &format!("/v1/products/{pid}"),
            Some(json!({ "cover_ref": cover_ref })),
        ) {
            Ok(_) => {
                self.products.stale = true;
                // The wall cover cache keys on (product,
                // language); drop this product's rows so
                // the new cover resolves next render.
                self.pd_covers.retain(|(id, _), _| id != pid);
                true
            }
            Err(e) => {
                self.msg = format!("设置产品图片失败：{e}");
                false
            }
        }
    }

    /// Set a product's image cover through the cover
    /// channel (line T4): the local dispatch lands the
    /// bytes in this library for a locally held product;
    /// a server-held product (own on the server, or the
    /// admin-dispatched catalog from the enterprise
    /// face) stores them server-side, where members land
    /// them by content hash. One call, both seats.
    fn pd_upload_cover(&mut self, pid: &str, bytes: &[u8]) -> bool {
        match self.call_work(
            "POST",
            &format!("/v1/products/{pid}/cover"),
            Some(json!({ "data_base64": b64e(bytes) })),
        ) {
            Ok(_) => {
                self.products.stale = true;
                self.pd_covers.retain(|(id, _), _| id != pid);
                true
            }
            Err(e) => {
                self.msg = format!("设置产品图片失败：{e}");
                false
            }
        }
    }

    /// Land a server-held product's image cover into
    /// this library's blob store when it is not here yet
    /// (line T4, admin 下发产品图片）: the wall and the
    /// detail paint `img:<hash>` from the local store
    /// only, so a dispatched image must arrive before it
    /// can show. Best-effort and silent — offline, the
    /// placeholder glyph stands and the next wall fill
    /// retries; the hash check refuses bytes that do not
    /// name themselves.
    fn pd_ensure_cover_blob(&self, pid: &str, cover_ref: &str) {
        let Some(hash) =
            qimu_core::store_misc::product_cover_image_hash(cover_ref)
        else {
            return;
        };
        let Some(local) = self.local.as_ref() else {
            return;
        };
        if local.file_get(hash).is_ok() || self.token.is_none() {
            return;
        }
        if let Ok(v) = self.call("GET", &format!("/v1/products/{pid}/cover"), None)
        {
            if let Some(bytes) = v
                .get("data_base64")
                .and_then(|x| x.as_str())
                .and_then(|d| b64d(d).ok())
            {
                if local.file_put(&bytes).map(|h| h == hash).unwrap_or(false) {
                    // The thumbnail seat may hold a Failed
                    // verdict from before the blob landed;
                    // it retries within its bounded window.
                }
            }
        }
    }

    /// Paint a product cover into `rect`: the image form
    /// cover-cropped, the version form through the
    /// standard cover slot's thumbnail, empty as the
    /// product glyph on the cover ground. Returns the
    /// rect's click response when `sense_click`.
    pub(super) fn pd_paint_cover(
        &mut self,
        ui: &mut egui::Ui,
        cover_ref: &str,
        rect: egui::Rect,
        sense_click: bool,
    ) -> egui::Response {
        let resp = ui.interact(
            rect,
            ui.id().with(("pd-cover", rect.min.x as i32, rect.min.y as i32)),
            if sense_click {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            },
        );
        let painter = ui.painter();
        painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
        if let Some(hash) = cover_ref.strip_prefix("img:") {
            if let Some(tex) = self.product_image_thumb(hash) {
                let [tw, th] = tex.size();
                let uv = cover_crop_uv(tw as f32, th as f32, rect);
                paint_tex_rounded_uv(painter, tex.id(), rect, egui::CornerRadius::same(6), uv);
                return resp;
            }
        } else if !cover_ref.is_empty() {
            if let Some(tex) = self.thumb(cover_ref, 0) {
                let [tw, th] = tex.size();
                let uv = cover_crop_uv(tw as f32, th as f32, rect);
                paint_tex_rounded_uv(painter, tex.id(), rect, egui::CornerRadius::same(6), uv);
                return resp;
            }
        }
        ChromeIcons.paint(
            ui,
            ChromeIcon::Product,
            rect.center(),
            36.0,
            palette_color(ICON_TINT),
        );
        resp
    }

    fn pd_create_form(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(palette_color(PANEL_BG))
            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
            .corner_radius(8)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    mini_title_text(tr("新建产品")),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.products.create_name)
                        .hint_text(tr("产品名称"))
                        .desired_width(ui.available_width()),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::multiline(&mut self.products.create_intro)
                        .hint_text(tr("产品简介（一句话说明这个产品）"))
                        .desired_width(ui.available_width())
                        .desired_rows(2),
                );
                ui.add_space(8.0);
                // Cover image seat (user ruling
                // 2026-12-13): pick at create time, preview
                // in the 16:9 cover shape, clearable; the
                // chosen cover_ref rides the create call.
                ui.horizontal(|ui| {
                    let cover = self
                        .products
                        .create_cover
                        .as_ref()
                        .map(|(cover_ref, _)| cover_ref.clone())
                        .unwrap_or_default();
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(160.0, 90.0),
                        egui::Sense::hover(),
                    );
                    self.pd_paint_cover(ui, &cover, rect, false);
                    ui.vertical(|ui| {
                        if btn_default(
                            ui,
                            tr(if cover.is_empty() {
                                "选择产品图片…"
                            } else {
                                "更换产品图片…"
                            }),
                        )
                        .clicked()
                        {
                            if let Some(picked) = self.pd_pick_cover_image() {
                                self.products.create_cover = Some(picked);
                            }
                        }
                        if !cover.is_empty()
                            && text_action(ui, tr("清除图片"), palette_color(TEXT_WEAK), 12.0)
                        {
                            self.products.create_cover = None;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if q_primary_button(ui, tr("创建产品")).clicked() {
                        let name = self.products.create_name.trim().to_string();
                        if name.is_empty() {
                            self.msg = "产品名称不能为空".into();
                        } else {
                            let folder_id = match &self.products.folder_sel {
                                Some(fid) if !fid.is_empty() => Some(fid.clone()),
                                _ => None,
                            };
                            // Re-put the cover bytes: the
                            // picked blob stood unreferenced
                            // while the form was open and may
                            // have passed the byte grace.
                            if let Some((_, bytes)) = &self.products.create_cover {
                                if let Some(local) = self.local.clone() {
                                    let _ = local.file_put(bytes);
                                }
                            }
                            match self.call_work(
                                "POST",
                                "/v1/products",
                                Some(json!({
                                    "name": name,
                                    "intro": self.products.create_intro.trim(),
                                    "folder_id": folder_id,
                                    "cover_ref": self.products.create_cover.as_ref().map(|(cover_ref, _)| cover_ref.clone()).unwrap_or_default(),
                                })),
                            ) {
                                Ok(_) => {
                                    self.products.create_name.clear();
                                    self.products.create_intro.clear();
                                    self.products.create_cover = None;
                                    self.products.create_open = false;
                                    self.products.stale = true;
                                    self.msg = "产品已创建".into();
                                }
                                Err(e) => self.msg = format!("创建产品失败：{e}"),
                            }
                        }
                    }
                    if btn_default(ui, tr("取消")).clicked() {
                        self.products.create_cover = None;
                        self.products.create_open = false;
                    }
                });
            });
    }

    /// The product card (designed for products, phase 1): the
    /// unified card skeleton (cover on top, title, body) with a
    /// product body — a material-composition line and a tag
    /// row — in place of the deck card's page count and status
    /// chips. A dispatched product's tag row leads with the
    /// cloud tag (never an origin chip), and its body carries
    /// the cache action row in the showroom deck card's
    /// posture.
    /// The dragged product card floating under the
    /// pointer (drag-float batch, user ruling
    /// 2026-12-21): the card's own cover / title / 缺译
    /// tag as the wall card presents them, at the press's
    /// whole-card size and grip. Nothing paints outside
    /// the wall clip.
    fn pd_paint_product_float(&mut self, ui: &egui::Ui, seat: &CardDragSeat) {
        let Some(pos) =
            ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
        else {
            return;
        };
        let clip = ui.clip_rect();
        if !clip.contains(pos) {
            return;
        }
        let (cover, fallback_language) = seat
            .ids
            .first()
            .and_then(|id| {
                self.products
                    .items
                    .iter()
                    .find(|p| &s(p, "id") == id)
                    .map(|p| {
                        let pair = self.pd_cover_of(p);
                        (
                            pair.vid.clone(),
                            pair.fallback_language,
                        )
                    })
            })
            .unwrap_or_default();
        let face = drag_float_face(
            seat.title.clone(),
            cover,
            0,
            None,
            None,
            CardTags {
                missing: !fallback_language.is_empty(),
                language: fallback_language,
                ..Default::default()
            },
        );
        let rect = drag_ghost_rect(pos, seat.grab, seat.size, clip);
        self.paint_drag_float(ui, rect, &face, seat.ids.len());
    }

    /// The dragged material card floating under the
    /// pointer (drag-float batch): the cover the material
    /// card presents — a photo's own image, a ppt
    /// reference's presented cover version — and its
    /// title. Kinds with no cover concept (pdf / video /
    /// word / excel / model3d / intro / link wear an icon
    /// on the card) float with the empty cover ground and
    /// the title, the card's own face minus its icon.
    /// Nothing paints outside the wall clip, so the
    /// material tree's drop rows stay uncovered.
    fn pd_paint_material_float(
        &mut self,
        ui: &egui::Ui,
        st: &mut ProductDetailState,
        materials: &[Value],
        seat: &CardDragSeat,
    ) {
        let Some(pos) =
            ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
        else {
            return;
        };
        let clip = ui.clip_rect();
        if !clip.contains(pos) {
            return;
        }
        let cover = seat
            .ids
            .first()
            .and_then(|id| materials.iter().find(|m| &s(m, "id") == id))
            .map(|m| {
                let m = m.clone();
                match s(&m, "kind").as_str() {
                    "photo" => qimu_core::store_misc::product_photo_cover_ref(
                        &s(&m, "path"),
                    )
                    .unwrap_or_default(),
                    "ppt" => {
                        let pos = materials
                            .iter()
                            .position(|x| s(x, "id") == s(&m, "id"))
                            .unwrap_or(0);
                        let presented = if st.view_lang.is_some() {
                            st.lang_present
                                .as_ref()
                                .and_then(|list| list.get(pos))
                                .map(|p| p.cover_vid.clone())
                                .filter(|v| !v.is_empty())
                        } else {
                            None
                        };
                        presented.unwrap_or_else(|| {
                            self.pd_canon_present(st, &m)
                                .map(|v| s(&v, "cover_vid"))
                                .unwrap_or_default()
                        })
                    }
                    _ => String::new(),
                }
            })
            .unwrap_or_default();
        let face = drag_float_face(
            seat.title.clone(),
            cover,
            0,
            None,
            None,
            CardTags::default(),
        );
        let rect = drag_ghost_rect(pos, seat.grab, seat.size, clip);
        self.paint_drag_float(ui, rect, &face, seat.ids.len());
    }

    fn pd_product_card(&mut self, ui: &mut egui::Ui, p: &Value, width: f32, order: &[String]) {
        let id = s(p, "id");
        let name = s(p, "name");
        // The cover the card presents under the current
        // presentation language (wall language-follow):
        // the preference-resolved counterpart of
        // cover_ref, or cover_ref itself while no
        // resolution stands.
        let cover_pair = self.pd_cover_of(p);
        let cover = cover_pair.vid.clone();
        let origin = s(p, "origin");
        // A dispatched product whose row this library served
        // is a cached copy; a `_remote` row is reference-only.
        let cached = p["_local"].as_bool().unwrap_or(false);
        let intro = s(p, "intro");
        let mc = i(p, "material_count");
        let kinds = p["material_kinds"].clone();
        let info = if mc > 0 {
            let mut parts = vec![craft_i18n::fmt(tr("{n} 个材料"), &[("n", &mc.to_string())])];
            for (key, template) in [
                ("ppt", "{n} 演示"),
                ("intro", "{n} 介绍"),
                ("video", "{n} 视频"),
                ("pdf", "{n} 文档"),
                ("word", "{n} Word"),
                ("excel", "{n} Excel"),
                ("model3d", "{n} 3D"),
                ("link", "{n} 链接"),
                ("photo", "{n} 照片"),
            ] {
                let n = i(&kinds, key);
                if n > 0 {
                    parts.push(craft_i18n::fmt(tr(template), &[("n", &n.to_string())]));
                }
            }
            parts.join(" · ")
        } else if !intro.is_empty() {
            intro.clone()
        } else {
            tr("暂无材料").to_string()
        };
        let folder_name = {
            let fid = s(p, "folder_id");
            if fid.is_empty() {
                String::new()
            } else {
                self.product_folder_name(&fid)
            }
        };
        let selected = selection_contains(
            &self.products.selected,
            &self.products.multi,
            &id,
        );
        // The whole-card gesture read (line XF),
        // allocated BEFORE the card so the card's own
        // cache-row actions — created after it, inside
        // the card — keep their own rects in the hit
        // test; the rect is the previous frame's
        // (ProductsState::card_rects). A card in its
        // first frame has no read yet and takes its
        // gestures from the next frame on.
        let signals = self.products.card_rects.get(&id).map(|rect| {
            std_card_signals(
                ui,
                *rect,
                ui.id().with(("product_card", id.as_str())),
                egui::Sense::click(),
            )
        });
        let resp = self.std_card(
            ui,
            StdCard {
                width,
                title: &name,
                cover: &cover,
                cover_page: 0,
                cover_lang: None,
                cover_presentation: None,
                selected,
                scope: None,
                variant: CardVariant::Normal,
                cut: self.page_ref.clipboard.is_cut(
                    crate::page_ref_state::ClipPayloadKind::Cards(crate::page_ref_state::ClipCardDomain::Product),
                    &id,
                ),
            },
            |app, ui| {
                ui.label(
                    egui::RichText::new(info)
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                card_tag_row(
                    ui,
                    // The merged tags (user ruling
                    // 2026-12-06 23:08): the product card's
                    // only one of the four is 缺译, on a
                    // fell-back cover presentation.
                    &CardTags {
                        missing: !cover_pair.fallback_language.is_empty(),
                        language: cover_pair.fallback_language.clone(),
                        ..Default::default()
                    },
                    |ui| {
                        if origin == "admin" {
                            pd_cloud_tag(ui);
                        }
                        if !folder_name.is_empty() {
                            chip(ui, &folder_name, palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG);
                        }
                        // Bottom-to-top review chip
                        // (ruling 2026-12-12): the cover
                        // version's mark and the product's
                        // own mark. The 缺译 mark rides the
                        // merged tags now (the tags'
                        // `missing` field).
                        // An image cover names no version,
                        // so only the product's own mark
                        // propagates onto the card.
                        let cover_versions: &[String] =
                            if cover.starts_with("img:") { &[] } else { std::slice::from_ref(&cover) };
                        app.paint_propagated_review_chip(
                            ui,
                            cover_versions,
                            "",
                            "",
                            &id,
                        );
                    },
                );
                if origin == "admin" {
                    // The cache row, in the showroom plaza
                    // card's posture: the download tool slot
                    // reads 缓存到本地 until the product is
                    // cached, then 已缓存（点击更新缓存） with
                    // the slot accent-filled; 取消缓存 beside
                    // it drops the local copy. Offline and
                    // uncached there is nothing to offer, so
                    // the row stays away (the plaza card's own
                    // gating).
                    if cached {
                        ui.horizontal(|ui| {
                            if app.tool_slot(
                                ui,
                                true,
                                true,
                                tr("更新离线副本"),
                                ChromeIcon::Download,
                            ) {
                                app.pd_cache_product(&id, &name);
                            }
                            if text_action(ui, tr("取消缓存"), palette_color(TEXT_WEAK), 12.0) {
                                app.pd_uncache_product(&id, &name);
                            }
                        });
                    } else if app.org_online() {
                        ui.horizontal(|ui| {
                            if app.tool_slot(ui, true, false, tr("准备离线副本"), ChromeIcon::Download)
                            {
                                app.pd_cache_product(&id, &name);
                            }
                        });
                    }
                }
            },
        );
        self.products.frame_rects.push(resp.response.rect);
        self.products
            .card_rects
            .insert(id.clone(), resp.response.rect);
        // The order drag's initiation (line B; tail line
        // A completes it): the shared long-press seat arms
        // it for every product card. An editable product's
        // drop rewrites the sort column; a dispatched
        // (admin) or another member's product is read-only
        // data whose catalog order is not ours to rewrite,
        // so its drop reseats only this client's personal
        // seat list (pd_order_editable / pd_wall) -- the
        // card still drags, the landing splits on
        // ownership. The batch is the effective selection across
        // the whole wall (2026-12-24): a selection
        // spanning folders travels whole and re-homes
        // whole at the drop seat; pd_wall resolves the
        // (folder, before) landing.
        let drag_editable = self.pd_order_editable(p);
        if matches!(&self.products.drag_press, Some(seat) if seat.carries(&id)) {
            paint_armed_wash(ui, resp.response.rect);
        }
        if self.products.drag_press.is_none() {
            if let Some((origin_pos, now)) = press_hit(ui, resp.response.rect) {
                let effective =
                    effective_selection(&self.products.selected, &self.products.multi);
                let ids = dragged_set(&effective, order, &id);
                self.products.drag_press = Some(CardDragSeat::new(
                    ids,
                    name.clone(),
                    origin_pos,
                    resp.response.rect,
                    now,
                ));
            }
        }
        if cover.is_empty() {
            // Placeholder cover: the product glyph centered on
            // the cover ground std_card_cover painted.
            ChromeIcons.paint(
                ui,
                ChromeIcon::Product,
                resp.inner.center(),
                36.0,
                palette_color(ICON_TINT),
            );
        }
        // The standard card's gesture signals (user
        // ruling 2026-12-06 21:42), read over the whole
        // card (line XF) from the read taken before the
        // card: a single click selects, a double click
        // opens the detail.
        if let Some(signals) = &signals {
            if matches!(&self.products.drag_press, Some(seat) if seat.carries(&id)) {
                // An armed order drag owns this gesture.
            } else if signals.open {
                self.open_product_detail(&id);
            } else if signals.select {
                self.page_ref.target.activate_card(
                    crate::page_ref_state::ListId::product_wall(&s(p, "folder_id")),
                    id.clone(),
                );
                let mods = ui.input(|inp| inp.modifiers);
                apply_wall_select(
                    &mut self.products.selected,
                    &mut self.products.multi,
                    order,
                    &id,
                    mods,
                );
            }
        }
        // Right-click mirror (line WS): the card's standing
        // operations under the shared menu construction —
        // 打开详情 (the double click's landing) and, for a
        // dispatched product, the cache seats the card face
        // itself carries, gated exactly as that row is
        // (cached offers the update + drop pair, uncached
        // and online offers the download, offline and
        // uncached offers nothing).
        let mut nodes: Vec<CardMenuNode> = vec![CardMenuNode::item(0, tr("打开详情"))];
        // Product image seats (user ruling 2026-12-13),
        // local products only: a dispatched product's
        // image needs blob distribution with the
        // snapshot (not built this phase), and a shared
        // product this user does not own is read-only.
        let cover_editable = drag_editable;
        if cover_editable {
            nodes.push(CardMenuNode::item(5, tr("编辑产品")));
            nodes.push(CardMenuNode::item(3, tr("设置产品图片")));
            if cover.starts_with("img:") {
                nodes.push(CardMenuNode::item(4, tr("移除产品图片")));
            }
        }
        if origin == "admin" {
            if cached {
                nodes.push(CardMenuNode::item(1, tr("更新离线副本")));
                nodes.push(CardMenuNode::item(2, tr("取消缓存")));
            } else if self.org_online() {
                nodes.push(CardMenuNode::item(1, tr("准备离线副本")));
            }
        }
        // The six-ability segment (line S6, base 100).
        // Delete splits on permission (fifth item):
        // own product 删除 (the wall confirm the bottom
        // bar arms); an admin product follows the
        // organisation model — an admin deletes as
        // 下架, an employee only removes it from their
        // own list; a cached copy deletes into the
        // trash. Execution is the one resolver (S7).
        let (del_enabled, del_label) = if origin == "admin" {
            if self.can_takedown_admin_product() {
                (self.org_online(), tr("下架"))
            } else if cached {
                (true, tr("删除副本"))
            } else {
                (true, tr("从列表移除"))
            }
        } else {
            (cover_editable, tr("删除"))
        };
        nodes.extend(six_ability_nodes(
            100,
            SixAbility::new(
                Some(true),
                Some(true),
                Some(self.clip_paste_compatible(
                    crate::page_ref_state::PasteFace::ProductWall,
                )),
                Some(del_enabled),
            )
            .delete_label(del_label),
        ));
        // Right-click selects first (line S6).
        if let Some(signals) = &signals {
            let is_selected = if self.products.multi.is_empty() {
                self.products.selected.as_deref() == Some(id.as_str())
            } else {
                self.products.multi.contains(&id)
            };
            if signals.response.secondary_clicked() {
                // Activation unconditional (library local
                // card caliber); selection reset only when
                // the card was unselected.
                self.page_ref.target.activate_card(
                    crate::page_ref_state::ListId::product_wall(&s(p, "folder_id")),
                    id.clone(),
                );
                if !is_selected {
                    apply_wall_select(
                        &mut self.products.selected,
                        &mut self.products.multi,
                        order,
                        &id,
                        egui::Modifiers::NONE,
                    );
                }
            }
        }
        nodes.extend(seam_menu_nodes(
            10,
            self.clip_paste_compatible(
                crate::page_ref_state::PasteFace::ProductWall,
            ),
        ));
        if let Some(signals) = &signals {
            match card_context_menu(&signals.response, 180.0, &nodes) {
                Some(n @ (10 | 11)) => {
                    let fid = s(p, "folder_id");
                    let group_ids: Vec<String> = self
                        .products
                        .items
                        .iter()
                        .filter(|x| s(x, "folder_id") == fid)
                        .map(|x| s(x, "id"))
                        .collect();
                    locate_seam_before(
                        &mut self.page_ref.target,
                        crate::page_ref_state::ListId::product_wall(&fid),
                        &group_ids,
                        &id,
                    );
                    clear_wall_selection(ui, &mut self.products.selected, &mut self.products.multi);
                    if seam_menu_pick(Some(n), 10) == Some(SeamMenuPick::Paste) {
                        self.clip_paste_internal();
                    }
                }
                Some(0) => self.open_product_detail(&id),
                Some(1) => self.pd_cache_product(&id, &name),
                Some(2) => self.pd_uncache_product(&id, &name),
                Some(3) => {
                    if let Some((_picked, bytes)) =
                        self.pd_pick_cover_image()
                    {
                        if self.pd_upload_cover(&id, &bytes) {
                            self.msg = "产品图片已设置".into();
                        }
                    }
                }
                Some(4) => {
                    if self.pd_set_cover(&id, "") {
                        self.msg = "产品图片已移除".into();
                    }
                }
                Some(5) => self.open_product_detail_edit(&id),
                Some(n) if n == 100 + SIX_COPY => {
                    self.clip_register_selection(false);
                }
                Some(n) if n == 100 + SIX_CUT => {
                    self.clip_register_selection(true);
                }
                Some(n) if n == 100 + SIX_PASTE => {
                    self.clip_paste_internal();
                }
                Some(n) if n == 100 + SIX_DELETE => {
                    self.delete_product_card(&id);
                }
                _ => {}
            }
        }
    }

    // ---------------- detail ----------------

    pub(crate) fn pd_detail_editable(&self, st: &ProductDetailState) -> bool {
        // A dispatched product stays read-only even when a
        // cached copy sits in this library (phase-1 posture:
        // shared / dispatched rows read-only) — the copy is
        // removed through the card's 取消缓存， never edited
        // into divergence from the catalog.
        if s(&st.detail["product"], "origin") == "admin" {
            return false;
        }
        st.detail["local"] == true || s(&st.detail["product"], "owner_id") == self.my_id
    }

    pub(super) fn pd_reload_detail(&mut self, st: &mut ProductDetailState) {
        if let Ok(v) = self.call_work("GET", &format!("/v1/products/{}", st.product_id), None) {
            st.detail = v;
        }
        let cover_ref = s(&st.detail["product"], "cover_ref");
        self.pd_ensure_cover_blob(&st.product_id.clone(), &cover_ref);
        // A reload lands back on the standing
        // presentation (the index face's discipline: the
        // switch is not remembered) and re-arms the
        // probe; an apply still in flight voids by the
        // sequence bump.
        st.view_lang = None;
        st.lang_present = None;
        st.lang_results = Vec::new();
        st.lang_pending = 0;
        st.lang_apply_seq += 1;
        st.lang_src = None;
        st.lang_avail = None;
        st.lang_probe_started = false;
        st.canonical_indexes = None;
        st.canonical_modules = None;
        st.published_showroom = None;
        st.canon_present = None;
        st.lang_canon_langs = Vec::new();
        self.products.stale = true;
    }

    /// Open one material along its kind's existing path: a
    /// canonical index material opens the canonical index
    /// face, a canonical version material the canonical
    /// module face, a PDF the system default application,
    /// a link the browser. Files are materialized under the cache directory
    /// (product snapshot line). Blob bytes come from
    /// this library when it holds them; a server-held
    /// product's blob is pulled once through the
    /// material-file door and landed in the local blob
    /// store, so the next open — and a later cache
    /// landing — is already local.
    fn pd_material_file(
        &mut self,
        st: &ProductDetailState,
        m: &Value,
    ) -> Result<std::path::PathBuf, String> {
        let path = s(m, "path");
        if path.is_empty() {
            return Err("该材料没有文件".into());
        }
        let Some((hash, file_name)) =
            qimu_core::store_misc::product_material_blob_ref(&path)
        else {
            return Err("材料文件引用无效".into());
        };
        let bytes = match self
            .local
            .as_ref()
            .and_then(|local| local.file_get(&hash).ok())
        {
            Some(b) => b,
            None => {
                // P4 sync-registered: the open click's
                // own pull, verdict in hand before the
                // external program launches.
                let v = self.call(
                    "GET",
                    &format!(
                        "/v1/products/{}/materials/{}/file",
                        st.product_id,
                        s(m, "id")
                    ),
                    None,
                )?;
                let data = v
                    .get("data_base64")
                    .and_then(|x| x.as_str())
                    .ok_or_else(|| "服务器未返回材料文件".to_string())?;
                let bytes = b64d(data)
                    .map_err(|_| "材料文件数据损坏".to_string())?;
                if let Some(local) = self.local.as_ref() {
                    let _ = local.file_put(&bytes);
                }
                bytes
            }
        };
        let dir = cache_dir().join("product-materials").join(&hash[..12]);
        let out = dir.join(&file_name);
        std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(&out, &bytes))
            .map_err(|e| format!("写入材料文件失败：{e}"))?;
        Ok(out)
    }

    pub(super) fn pd_open_material(&mut self, st: &mut ProductDetailState, m: &Value) {
        match s(m, "kind").as_str() {
            // Display face (and the customer face over it,
            // however it was entered): play in place. The
            // edit face keeps opening the canonical target.
            "ppt" if !st.detail_edit || st.customer_mode => {
                let mid = s(m, "id");
                let bytes = if st.detail["local"] == true {
                    self.local
                        .as_ref()
                        .ok_or_else(|| "本地库未打开".to_string())
                        .and_then(|local| {
                            let snapshot = {
                                let store = local
                                    .store
                                    .lock()
                                    .map_err(|_| "本地库暂不可用".to_string())?;
                                let material = store.get_product_material(&mid)?;
                                // The row must be this
                                // product's own material —
                                // a stale detail payload
                                // never plays another
                                // product's deck.
                                if material.product_id != st.product_id
                                    || material.kind != "ppt"
                                {
                                    return Err("材料不属于当前产品".into());
                                }
                                store.product_material_export(
                                    &material,
                                    st.view_lang.as_deref(),
                                )?
                            };
                            let (pages, _bindings, binding_scripts) =
                                snapshot.ok_or("无法解析演示材料")?;
                            if pages.is_empty() {
                                return Err(
                                    "没有可播放页面，请检查材料引用".into()
                                );
                            }
                            let mut deck =
                                qimu_core::assemble::assemble(&pages)?;
                            // Speaker scripts ride along, as
                            // on every other playback seat —
                            // the presenter view reads them
                            // from these same bytes.
                            let mut cursor = 0usize;
                            for scripts in &binding_scripts {
                                for script in scripts {
                                    if !script.is_empty() {
                                        qimu_core::pptx::set_notes_text(
                                            &mut deck, cursor, script,
                                        );
                                    }
                                    cursor += 1;
                                }
                            }
                            deck.to_bytes()
                        })
                } else {
                    self.share_canonical_material_bytes_lang(
                        &st.product_id,
                        &mid,
                        &s(m, "ref_kind"),
                        &s(m, "ref_id"),
                        st.view_lang.as_deref(),
                    )
                };
                match bytes {
                    Ok(data) => { self.open_show_views(&s(m,"title"), &data, DcMode::Play, 0); }
                    Err(e) => self.msg = format!("无法播放演示：{e}"),
                }
            }
            "ppt" => match s(m, "ref_kind").as_str() {
                "module_index" => {
                    let ref_id = s(m, "ref_id");
                    self.pd_open_canonical_index(&ref_id);
                }
                "module_version" => {
                    let ref_id = s(m, "ref_id");
                    self.pd_open_canonical_version(&ref_id);
                }
                "showroom" => {
                    // Line C-demo: an invalid reference
                    // says so instead of opening stale
                    // pages; a live one opens through the
                    // shared showroom deck seat.
                    let status = self
                        .pd_canon_present(st, m)
                        .map(|v| s(&v, "ref_status"))
                        .unwrap_or_default();
                    if !status.is_empty() && status != "live" {
                        self.msg = tr("引用演示已失效（已下架、删除或未发布），材料保留可删除").to_string();
                    } else {
                        let ref_id = s(m, "ref_id");
                        let title = s(m, "title");
                        self.open_deck_for_ref("showroom", &ref_id, &title);
                    }
                }
                // Q8：已下线的旧材料行点击不再毫无反应。
                _ => self.msg = "无效的演示材料引用".into(),
            },
            // File materials open with the system default
            // program (video / Word / 3D model included —
            // no built-in viewer for those, user ruling
            // 2026-12-13). A blob-form row materializes
            // from the blob store first (product snapshot
            // line), so a shared, dispatched or saved
            // product can open on this machine.
            "pdf" => match self.pd_material_file(st, m) {
                Ok(path) => {
                    let title = s(m, "title");
                    let shown = path.display().to_string();
                    self.pdf_open_local(
                        &shown,
                        if title.is_empty() { &shown } else { &title },
                    );
                }
                Err(e) => self.msg = e,
            },
            "video" | "word" | "excel" | "model3d" | "image" => {
                match self.pd_material_file(st, m) {
                    Ok(path) => {
                        if let Err(e) = spawn_open(&path) {
                            self.msg = format!("打开文件失败：{e}");
                        }
                    }
                    Err(e) => self.msg = e,
                }
            }
            "photo" => {
                // Land the blob locally first (a
                // server-held product's photo pulls
                // through the material-file door), so
                // the album viewer decodes it through
                // the standing image-thumb channel.
                let _ = self.pd_material_file(st, m);
                st.photo_open = Some(s(m, "id"));
            }
            "intro" => {
                st.intro_title_draft = s(m, "title");
                st.intro_body_draft = s(m, "body");
                st.intro_open = Some(s(m, "id"));
            }
            "link" => {
                let url = s(m, "url");
                if url.is_empty() {
                    self.msg = "该材料没有链接地址".into();
                } else if let Some(ctx) = &self.egui_ctx {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                }
            }
            // Unknown kinds (new material types from
            // parallel lines) open externally from their
            // local file; a row with no file opens nowhere.
            _ => {
                if !s(m, "path").is_empty() {
                    match self.pd_material_file(st, m) {
                        Ok(path) => {
                            if let Err(e) = spawn_open(&path) {
                                self.msg = format!("打开文件失败：{e}");
                            }
                        }
                        Err(e) => self.msg = e,
                    }
                }
            }
        }
    }

    /// The canonical index list for the add-material
    /// panel and the material rows' names (line SR2-a),
    /// read once per detail session through the same
    /// work channel the canonical index face reads it
    /// through.
    fn pd_canonical_indexes<'a>(&mut self, st: &'a mut ProductDetailState) -> &'a [Value] {
        if st.canonical_indexes.is_none() {
            let rows = self
                .call_work("GET", "/v1/module-indexes", None)
                .ok()
                .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            st.canonical_indexes = Some(rows);
        }
        st.canonical_indexes.as_deref().unwrap_or(&[])
    }

    /// The canonical module list for the add-material
    /// panel's module_version rows (line SR2-a), cached
    /// alongside the index list.
    fn pd_canonical_modules<'a>(&mut self, st: &'a mut ProductDetailState) -> &'a [Value] {
        if st.canonical_modules.is_none() {
            let rows = self
                .call_work("GET", "/v1/modules", None)
                .ok()
                .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            st.canonical_modules = Some(rows);
        }
        st.canonical_modules.as_deref().unwrap_or(&[])
    }

    /// The published demos the add-material selector
    /// offers (line C-demo): ONLY currently published
    /// (`live`), canon-anchored items — pending /
    /// rejected / down / legacy rows never list, on
    /// either holder. A local product reads this
    /// library's showroom rows; a server-held product
    /// reads the organization's live list. Cached per
    /// detail session like the canonical lists.
    fn pd_published_showroom<'a>(&mut self, st: &'a mut ProductDetailState) -> &'a [Value] {
        if st.published_showroom.is_none() {
            let rows = if st.detail["local"] == true {
                self.local
                    .as_ref()
                    .map(|local| local.list_local_showroom(None))
                    .unwrap_or_default()
            } else {
                self.call("GET", "/v1/showroom?state=live", None)
                    .ok()
                    .and_then(|v| v.get("items").and_then(Value::as_array).cloned())
                    .unwrap_or_default()
            };
            st.published_showroom = Some(
                rows.into_iter()
                    .filter(|it| {
                        s(it, "state") == "live" && !s(it, "canon_index_id").is_empty()
                    })
                    .collect(),
            );
        }
        st.published_showroom.as_deref().unwrap_or(&[])
    }

    /// Open a module_index material: land the canonical
    /// index face on that index (the face's own
    /// SelectIndex landing), whose working face reads the
    /// same unified resolution chain the material's
    /// presentation follows. Also the landing for a
    /// canonical index share (line SR3-d).
    pub(super) fn pd_open_canonical_index(&mut self, index_id: &str) {
        if self.index.canonical_selected_id.as_deref() != Some(index_id) {
            self.index.canonical_wall_selected_id = Some(index_id.to_string());
            self.index.canonical_selected_id = Some(index_id.to_string());
            self.page_ref.target.leave_workspace();
            self.index.route_to(crate::index::IndexPage::Details);
            self.index.canonical_pick_open = false;
            self.change_version = None;
        }
        self.navigate_to(Page::Index);
    }

    /// Open a module_version material: land the canonical
    /// module face (#31) on the version's module with the
    /// material's version selected — the open goes through
    /// the standing unit door, then the fresh frame's
    /// selection is pointed at the material's version and
    /// the frame reloaded so its pages are that version's.
    fn pd_open_canonical_version(&mut self, version_id: &str) {
        let module_id = self
            .call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
            .ok()
            .and_then(|v| v.get("version").map(|ver| s(ver, "module_id")))
            .unwrap_or_default();
        if module_id.is_empty() {
            self.msg = "该版本已不存在".into();
            return;
        }
        self.navigate_to(Page::Content);
        self.open_unit_detail(&module_id);
        let mut reselect = false;
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == module_id {
                if let Some(cu) = &mut st.canonical {
                    if cu.versions.iter().any(|v| v.id == version_id) {
                        cu.selected_version = Some(version_id.to_string());
                        reselect = true;
                    }
                }
            }
        }
        if reselect {
            self.reload_canonical_frame(&module_id);
        }
    }

    /// One canonical material's standing presentation
    /// facts (line SR2-b), read through the work channel
    /// at the standing (preference) language and cached
    /// per detail session under that language — the read
    /// the material rows borrow their cover version's
    /// review mark from. None when the read does not
    /// answer a canonical presentation (the material is
    /// not canonical, or its holder did not answer); the
    /// miss is cached with the hits, so a row never
    /// re-reads per frame.
    fn pd_canon_present(
        &mut self,
        st: &mut ProductDetailState,
        m: &Value,
    ) -> Option<Value> {
        let lang = self.pref_lang();
        if st
            .canon_present
            .as_ref()
            .map(|(l, _)| l != &lang)
            .unwrap_or(false)
        {
            st.canon_present = None;
        }
        let mid = s(m, "id");
        if let Some((_, map)) = &st.canon_present {
            if let Some(v) = map.get(&mid) {
                return if v.is_null() { None } else { Some(v.clone()) };
            }
        }
        let pid = st.product_id.clone();
        let got = self
            .call_work(
                "GET",
                &format!(
                    "/v1/products/{pid}/materials/{mid}/presentation?language={lang}"
                ),
                None,
            )
            .ok()
            .filter(|v| v["canonical"].as_bool() == Some(true));
        let entry = got.clone().unwrap_or(Value::Null);
        st.canon_present
            .get_or_insert_with(|| (lang, std::collections::HashMap::new()))
            .1
            .insert(mid, entry);
        got
    }

    /// One canonical material's switched presentation
    /// (line SR2-b): the presentation read at the target
    /// language, rolled into the row's vocabulary — a
    /// sequence that landed whole in the target presents
    /// it (Bound, the counterpart disposition); any page
    /// that fell back wears the one 缺译 mark both
    /// fallback kinds share (rulings 2026-12-06 00:19 /
    /// 2026-12-04 01:09); an empty sequence is
    /// Unavailable. The cover version and its borrowed
    /// review mark ride along. A read that does not
    /// answer leaves the material standing (Kept) — the
    /// switch never invents a presentation.
    fn pd_canon_switch_present(
        &mut self,
        pid: &str,
        src: &PdMatSrc,
        target: &str,
    ) -> PdMatPresent {
        let code = lang_code_of(target);
        let got = self
            .call_work(
                "GET",
                &format!(
                    "/v1/products/{pid}/materials/{}/presentation?language={code}",
                    src.mat_id
                ),
                None,
            )
            .ok()
            .filter(|v| v["canonical"].as_bool() == Some(true));
        match got {
            Some(v) => {
                let pages = v["page_count"].as_u64().unwrap_or(0);
                let mark = if pages == 0 {
                    LangSwitchMark::Unavailable
                } else if v["all_in_language"].as_bool() == Some(true) {
                    LangSwitchMark::Bound {
                        backtracked: false,
                    }
                } else {
                    LangSwitchMark::Missing {
                        scattered: false,
                        marked: false,
                    }
                };
                PdMatPresent {
                    cover_vid: s(&v, "cover_vid"),
                    fallback_languages: match v["fallback_languages"].as_array() {
                        Some(values) => values.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
                        None => {
                            let actual = s(&v, "landed_language");
                            if language_falls_back(&actual, &code) { vec![actual] } else { Vec::new() }
                        }
                    },
                    mark: Some(mark),
                    review: v
                        .get("mark")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                }
            }
            None => PdMatPresent {
                cover_vid: src.stand_cover.clone(),
                fallback_languages: Vec::new(),
                mark: Some(LangSwitchMark::Kept),
                review: None,
            },
        }
    }

    /// Probe the top product detail's switchable
    /// languages: a canonical material's standing
    /// presentation is read (its cover version seeds
    /// stand_cover; its presentable languages become the
    /// face's available set), and every other material -
    /// PDF / link rows and the retired legacy deck /
    /// index rows (line R7b) alike - is language-neutral
    /// and presents verbatim in every language. No
    /// lang-resolve harvest is flown anymore: since
    /// SR2-b the canonical switch resolves through the
    /// unified chain, and the legacy targets' switch
    /// retired with their read arms.
    pub(super) fn probe_product_lang(&mut self) {
        let (pid, materials) = match self.products.stack.top() {
            ProductsFrame::Detail(d) => (
                d.product_id.clone(),
                d.detail["materials"].as_array().cloned().unwrap_or_default(),
            ),
            _ => return,
        };
        if let ProductsFrame::Detail(d) = self.products.stack.top_mut() {
            d.lang_probe_started = true;
        }
        let mut srcs: Vec<PdMatSrc> = Vec::new();
        let mut canon_langs: Vec<String> = Vec::new();
        for m in &materials {
            let mid = s(m, "id");
            if s(m, "kind") != "ppt" {
                // PDF / link materials are
                // language-neutral: no resolve inputs,
                // they present verbatim in every
                // language.
                srcs.push(PdMatSrc {
                    mat_id: mid,
                    stand_cover: String::new(),
                    canon: None,
                });
                continue;
            }
            match s(m, "ref_kind").as_str() {
                "module_index" | "module_version" | "showroom" => {
                    // Canonical materials (SR2-a) never
                    // ride the legacy counterpart switch -
                    // no /v1/lang-resolve items, ever. Since
                    // SR2-b their switch is resolved through
                    // the unified chain instead: the probe
                    // reads the material's standing
                    // presentation (its cover version seeds
                    // stand_cover; its presentable languages
                    // join the face's available set), and
                    // the apply re-reads the presentation at
                    // the target language, synchronously -
                    // the canonical faces are synchronous
                    // local dispatch, so no flight is flown
                    // for them.
                    let pres = self
                        .call_work(
                            "GET",
                            &format!(
                                "/v1/products/{pid}/materials/{mid}/presentation?language={}",
                                self.pref_lang()
                            ),
                            None,
                        )
                        .ok()
                        .filter(|v| v["canonical"].as_bool() == Some(true));
                    let stand_cover = pres
                        .as_ref()
                        .map(|v| s(v, "cover_vid"))
                        .unwrap_or_default();
                    if let Some(v) = &pres {
                        if let Some(langs) = v["languages"].as_array() {
                            for l in langs {
                                let code =
                                    lang_code_of(l.as_str().unwrap_or_default());
                                if !code.is_empty() && !canon_langs.contains(&code) {
                                    canon_langs.push(code);
                                }
                            }
                        }
                    }
                    srcs.push(PdMatSrc {
                        mat_id: mid,
                        stand_cover,
                        canon: Some((s(m, "ref_kind"), s(m, "ref_id"))),
                    });
                }
                _ => {
                    srcs.push(PdMatSrc {
                        mat_id: mid,
                        stand_cover: String::new(),
                        canon: None,
                    });
                }
            }
        }
        if let ProductsFrame::Detail(d) = self.products.stack.top_mut() {
            if d.product_id == pid {
                d.lang_src = Some(srcs);
                d.lang_canon_langs = canon_langs.clone();
                d.lang_avail = Some(canon_langs);
            }
        }
    }

    /// Apply (or, with None, clear) the top product
    /// detail's language switch: every canonical ppt
    /// material re-resolves against the target language
    /// through the unified chain's presentation read
    /// (line SR2-b, synchronously - no flight is flown),
    /// and every other material stands as it is. Nothing
    /// is written: the product, its materials and the
    /// store are untouched, and clearing restores the
    /// standing presentation exactly. (The legacy deck /
    /// index materials once rode the lang-resolve
    /// flights here; line R7b retired that road with
    /// their read arms.)
    pub(super) fn pd_lang_switch(&mut self, target: Option<String>) {
        let pid = match self.products.stack.top() {
            ProductsFrame::Detail(d) => d.product_id.clone(),
            _ => return,
        };
        let Some(target) = target else {
            if let ProductsFrame::Detail(d) = self.products.stack.top_mut() {
                if d.product_id == pid {
                    d.lang_apply_seq += 1;
                    d.lang_pending = 0;
                    d.lang_results = Vec::new();
                    d.view_lang = None;
                    d.lang_present = None;
                }
            }
            self.say("已切回原文");
            return;
        };
        let srcs = match self.products.stack.top() {
            ProductsFrame::Detail(d) => d.lang_src.clone(),
            _ => None,
        };
        let Some(srcs) = srcs else { return };
        let stand_now = self.pref_lang();
        match self.products.stack.top_mut() {
            ProductsFrame::Detail(d) if d.product_id == pid => {
                d.lang_apply_seq += 1;
                // The standing language is captured at
                // the first apply; a switch-to-switch
                // keeps the original standing language
                // (the deck face's own language never
                // moves either).
                if d.view_lang.is_none() {
                    d.lang_stand = stand_now;
                }
            }
            _ => return,
        }
        let mut results: Vec<Option<PdMatPresent>> = vec![None; srcs.len()];
        for (idx, src) in srcs.iter().enumerate() {
            if src.canon.is_some() {
                // Canonical materials (line SR2-b)
                // resolve at the target through the
                // unified chain's presentation read -
                // synchronously, in this loop, never
                // through the lang-resolve flights.
                results[idx] = Some(self.pd_canon_switch_present(&pid, src, &target));
                continue;
            }
            results[idx] = Some(PdMatPresent {
                cover_vid: src.stand_cover.clone(),
                fallback_languages: Vec::new(),
                mark: Some(LangSwitchMark::Kept),
                review: None,
            });
        }
        if let ProductsFrame::Detail(d) = self.products.stack.top_mut() {
            if d.product_id == pid {
                d.lang_results = results;
                d.lang_pending = 0;
                d.lang_present = Some(
                    d.lang_results
                        .iter()
                        .map(|r| {
                            r.clone().unwrap_or(PdMatPresent {
                                cover_vid: String::new(),
                                fallback_languages: Vec::new(),
                                mark: None,
                                review: None,
                            })
                        })
                        .collect(),
                );
                d.view_lang = Some(target.clone());
            }
        }
        self.say(format!(
            "已切换为{}视图（只读）",
            self.lang_list_name(&target)
        ));
    }

    /// The wall card's cover under the current
    /// presentation language (wall language-follow,
    /// user ruling 2026-12-04): the preference-resolved
    /// cover pair for the product, or the raw cover_ref
    /// while no resolution stands cached.
    fn pd_cover_of(&self, p: &Value) -> IndexCover {
        let pref = self.pref_lang();
        self.pd_covers
            .get(&(s(p, "id"), pref))
            .cloned()
            .unwrap_or_else(|| IndexCover {
                vid: s(p, "cover_ref"),
                fallback_language: String::new(),
            })
    }

    /// Resolve one product's cover at the current
    /// preference through the canonical thumbnail
    /// channel (line UA; VG item 25): a product's
    /// cover_ref names a canonical module version — a
    /// multi-language bundle whose id never moves with
    /// language — so the id itself stands as the cover,
    /// and the channel's resolution half
    /// (`LocalStore::module_version_page` at the
    /// preference: the unified chain, the base order
    /// walked on a miss) answers the language the cover
    /// page actually lands in. A landing outside the
    /// preference is the fell-back presentation the
    /// card's 缺译 tag rides (the one mark both
    /// fallback kinds share, ruling 2026-12-06 00:19).
    /// A cover the channel cannot answer (not a
    /// canonical module version in this library) stands
    /// raw and unmarked — the payload fallback posture.
    /// (The cover once resolved through the legacy
    /// lang-resolve counterpart machinery,
    /// `index_cover_at_lang`; the language spec retires
    /// that chain as a resolution basis, and this face
    /// no longer rides it.)
    fn pd_cover_resolve(&self, p: &Value) -> IndexCover {
        let cover_ref = s(p, "cover_ref");
        if cover_ref.is_empty() {
            return IndexCover::default();
        }
        // The image form is language-neutral: it stands
        // as itself in every preference and never wears
        // the 缺译 mark.
        if cover_ref.starts_with("img:") {
            return IndexCover {
                vid: cover_ref,
                fallback_language: String::new(),
            };
        }
        let pref = self.pref_lang();
        if pref.is_empty() {
            return IndexCover {
                vid: cover_ref,
                fallback_language: String::new(),
            };
        }
        if let Some((_, landed, _)) = self
            .local
            .as_ref()
            .and_then(|l| l.module_version_page(&cover_ref, 0, Some(&pref)))
        {
            return IndexCover {
                vid: cover_ref,
                fallback_language: if language_falls_back(&landed, &pref) { landed } else { String::new() },
            };
        }
        IndexCover {
            vid: cover_ref,
            fallback_language: String::new(),
        }
    }

    /// Returns true when the frame should close (back action
    /// or the product was deleted).
    ///
    /// Detail redesign (user ruling 2026-12-13): the
    /// std_title row stands, then a cover + info header
    /// (left 16:9 cover — the product image, click to
    /// change while editable — right the intro in display
    /// form with an 编辑 seat opening the form, and the
    /// tag row), the materials as a standard card wall,
    /// add-material behind the section head's button in
    /// the standard modal, and the danger zone weakened
    /// at the page foot. Material open/delete, the
    /// language switch, review marks, the cloud tag,
    /// folder assignment and the bottom-bar back all keep
    /// their standing seats.
    fn pd_detail(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState) -> bool {
        if st.customer_mode {
            return self.pd_customer_body(ui, st);
        }
        let product = st.detail["product"].clone();
        let materials = st.detail["materials"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        // Switched view = read-only (the index/deck
        // detail discipline): every write on this face
        // keys off `editable`.
        let editable =
            self.pd_detail_editable(st) && st.detail_edit && st.view_lang.is_none();
        let pid = st.product_id.clone();
        let mut close = false;
        // The material drag's housekeeping (line B): the
        // shared gate; Escape aborts; the release frame
        // keeps the seat for the tree / wall resolves,
        // the frame after clears the unresolved.
        card_drag_housekeep(ui, &mut st.mat_press);
        if matches!(&st.mat_press, Some(p) if p.armed())
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            st.mat_press = None;
        }
        if !ui.input(|i| i.pointer.primary_down() || i.pointer.any_released()) {
            st.mat_press = None;
        }

        ui.horizontal(|ui| {
            ui.label(std_title_text(&s(&product, "name")));
            if st.detail_edit {
                chip(ui, tr("编辑产品"), palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG);
            }
            self.paint_object_review_chip_for(ui, "product", &pid);
            if s(&product, "origin") == "admin" {
                pd_cloud_tag(ui);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn_default(ui, tr("客户展示")).clicked() {
                    self.pd_enter_customer(st);
                }
                let updated = i(&product, "updated_ms");
                if updated > 0 {
                    ui.label(
                        egui::RichText::new(format!("更新于 {}", fmt_time(updated)))
                            .size(11.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
            });
        });
        // Offline readiness (verify 5619ac56): the display
        // face's one check, judged by the standing visit
        // audit (line C-visit) plus an actual assembly of
        // every PPT material in the language this face
        // stands in — never a second, weaker verdict that
        // can call a product ready while the visit check
        // blocks it. The edit face does not carry it.
        if !st.detail_edit {
            // The report is keyed to the product state it
            // judged: an edit, a cache refresh or a language
            // switch retires it instead of presenting a
            // stale verdict as the last check.
            let report_id = egui::Id::new((
                "offline-report",
                &pid,
                i(&product, "updated_ms"),
                materials.len(),
                st.view_lang.clone(),
            ));
            ui.horizontal_wrapped(|ui| {
                if st.detail["local"] == true {
                    if ui.button(tr("检查离线演示材料")).clicked() {
                        let language = st
                            .view_lang
                            .clone()
                            .or_else(|| self.content_lang_pref.clone());
                        let mut blocking: Vec<String> = Vec::new();
                        let mut warnings: Vec<String> = Vec::new();
                        let mut online = 0usize;
                        let mut external = 0usize;
                        for m in &materials {
                            match s(m, "kind").as_str() {
                                "link" => online += 1,
                                "pdf" | "video" | "word" | "excel"
                                | "model3d" | "photo" => external += 1,
                                _ => {}
                            }
                        }
                        match &self.local {
                            Some(local) => {
                                // The visit audit first: its
                                // blocking locations dedupe the
                                // assembly failures below.
                                let mut blocked_materials =
                                    std::collections::HashSet::new();
                                match local.store.lock() {
                                    Ok(store) => match store.visit_check(
                                        &qimu_core::visit_check::VisitCheckRequest {
                                            product_ids: vec![pid.clone()],
                                            language: language.clone(),
                                            ..Default::default()
                                        },
                                    ) {
                                        Ok(report) => {
                                            for issue in report.issues {
                                                let line = format!(
                                                    "{}：{}",
                                                    issue.location_name,
                                                    issue.detail
                                                );
                                                match issue.severity {
                                                    qimu_core::visit_check::VisitSeverity::Blocking => {
                                                        blocked_materials
                                                            .insert(issue.location_id);
                                                        blocking.push(line);
                                                    }
                                                    qimu_core::visit_check::VisitSeverity::Warning => {
                                                        warnings.push(line)
                                                    }
                                                }
                                            }
                                        }
                                        Err(e) => blocking.push(e),
                                    },
                                    Err(_) => blocking
                                        .push("本地库暂不可用".into()),
                                }
                                for m in &materials {
                                    if s(m, "kind") != "ppt"
                                        || blocked_materials
                                            .contains(&s(m, "id"))
                                    {
                                        continue;
                                    }
                                    let result = local
                                        .assemble_product_material_deck_lang(
                                            &s(m, "ref_kind"),
                                            &s(m, "ref_id"),
                                            language.as_deref(),
                                        );
                                    if !matches!(
                                        result,
                                        Some(Ok((ref bytes, n)))
                                            if n > 0 && !bytes.is_empty()
                                    ) {
                                        blocking.push(format!(
                                            "{}：无法离线组装",
                                            s(m, "title")
                                        ));
                                    }
                                }
                            }
                            None => blocking.push("本地库未打开".into()),
                        }
                        let verdict = if !blocking.is_empty() {
                            "不可离线"
                        } else if !warnings.is_empty() {
                            "可离线，但有提醒"
                        } else {
                            "全绿，可离线"
                        };
                        let mut parts = vec![format!(
                            "{} 项材料，{} 个网址需联网，{} 项需外部应用",
                            materials.len(),
                            online,
                            external
                        )];
                        parts.extend(blocking);
                        parts.extend(warnings);
                        let summary =
                            format!("{verdict}。{}", parts.join("；"));
                        ui.data_mut(|d| d.insert_temp(report_id, summary));
                    }
                    if let Some(report) = ui
                        .data_mut(|d| d.get_temp::<String>(report_id))
                    {
                        ui.label(format!("上次检查 · {report}"));
                    }
                } else {
                    ui.label(tr(
                        "当前使用在线材料。外出前请在产品列表准备离线副本。",
                    ));
                }
            });
        }
        // Integrity banner (cross-library snapshot
        // line): materials that stand in the list but do
        // not open in this library are named here, with
        // the repair door when their deck blobs stand
        // locally — never a complete-looking list whose
        // PPT rows are silently dead.
        let material_issues = st.detail["material_issues"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if !material_issues.is_empty() {
            let names: Vec<String> = material_issues
                .iter()
                .map(|issue| {
                    let title = s(issue, "title");
                    let shown = if title.is_empty() {
                        s(issue, "kind")
                    } else {
                        title
                    };
                    format!("「{shown}」{}", s(issue, "reason"))
                })
                .collect();
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "{} 个材料在本机打不开：{}",
                        material_issues.len(),
                        names.join("；")
                    ))
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
                );
                let repairable = material_issues
                    .iter()
                    .any(|issue| issue["repairable"] == true);
                if repairable
                    && st.detail["local"] == true
                    && btn_default(ui, tr("修复材料引用")).clicked()
                {
                    match self.call_work(
                        "POST",
                        &format!("/v1/products/{pid}/materials/repair"),
                        Some(json!({})),
                    ) {
                        Ok(v) => {
                            let repaired = v
                                .get("repaired")
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            self.msg = format!(
                                "已修复 {repaired} 个材料引用"
                            );
                            self.pd_reload_detail(st);
                        }
                        Err(e) => {
                            self.msg = format!("修复失败：{e}")
                        }
                    }
                }
            });
            ui.add_space(10.0);
        }
        ui.add_space(15.0);

        ui.horizontal_top(|ui| {
        // ---- left material file tree (2026-12-13) ----
        ui.vertical(|ui| {
            ui.set_width(220.0);
            ui.set_min_width(220.0);
            self.pd_mat_tree(ui, st, &materials, editable);
        });
        ui.add_space(16.0);
        ui.vertical(|ui| {
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show(ui, |ui| {
            // ---- cover + info header ----
            let cover_ref = s(&product, "cover_ref");
            ui.horizontal_top(|ui| {
                let cover_w = 320.0f32.min(ui.available_width() * 0.45);
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(cover_w, cover_w * 9.0 / 16.0),
                    egui::Sense::hover(),
                );
                let resp = self.pd_paint_cover(ui, &cover_ref, rect, editable);
                if editable {
                    let resp = resp.on_hover_text(tr(if cover_ref.starts_with("img:") {
                        "点击更换产品图片"
                    } else {
                        "点击设置产品图片"
                    }));
                    if resp.clicked() {
                        if let Some((_picked, bytes)) =
                            self.pd_pick_cover_image()
                        {
                            if self.pd_upload_cover(&pid, &bytes) {
                                self.pd_reload_detail(st);
                                self.msg = "产品图片已设置".into();
                            }
                        }
                    }
                }
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.set_min_width((ui.available_width() - 4.0).max(120.0));
                    if editable && st.info_editing {
                        ui.add(
                            egui::TextEdit::singleline(&mut st.name_draft)
                                .hint_text(tr("产品名称"))
                                .desired_width(ui.available_width()),
                        );
                        ui.add_space(6.0);
                        ui.add(
                            egui::TextEdit::multiline(&mut st.intro_draft)
                                .hint_text(tr("产品简介"))
                                .desired_width(ui.available_width())
                                .desired_rows(3),
                        );
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(tr("文件夹："))
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            let cur = s(&product, "folder_id");
                            if ui.selectable_label(cur.is_empty(), tr("未分组")).clicked() {
                                let _ = self.call_work(
                                    "PATCH",
                                    &format!("/v1/products/{pid}"),
                                    Some(json!({ "folder_id": Value::Null })),
                                );
                                self.pd_reload_detail(st);
                            }
                            for f in self.products.folders.clone() {
                                let fid = s(&f, "id");
                                if ui.selectable_label(cur == fid, s(&f, "name")).clicked() {
                                    let _ = self.call_work(
                                        "PATCH",
                                        &format!("/v1/products/{pid}"),
                                        Some(json!({ "folder_id": fid })),
                                    );
                                    self.pd_reload_detail(st);
                                }
                            }
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if q_primary_button(ui, tr("保存")).clicked() {
                                let name = st.name_draft.trim().to_string();
                                if name.is_empty() {
                                    self.msg = "产品名称不能为空".into();
                                } else {
                                    match self.call_work(
                                        "PATCH",
                                        &format!("/v1/products/{pid}"),
                                        Some(json!({
                                            "name": name,
                                            "intro": st.intro_draft.trim(),
                                        })),
                                    ) {
                                        Ok(_) => {
                                            st.info_editing = false;
                                            self.products.stale = true;
                                            self.pd_reload_detail(st);
                                            self.msg = "产品信息已保存".into();
                                        }
                                        Err(e) => self.msg = format!("保存失败：{e}"),
                                    }
                                }
                            }
                            if btn_default(ui, tr("取消")).clicked() {
                                st.name_draft = s(&product, "name");
                                st.intro_draft = s(&product, "intro");
                                st.info_editing = false;
                            }
                        });
                    } else {
                        let intro = s(&product, "intro");
                        if intro.is_empty() {
                            ui.label(
                                egui::RichText::new(tr("暂无简介"))
                                    .size(12.5)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        } else {
                            ui.add(
                                egui::Label::new(egui::RichText::new(intro).size(12.5)).wrap(),
                            );
                        }
                        ui.add_space(8.0);
                        // Tag row: material composition,
                        // folder, origin.
                        ui.horizontal_wrapped(|ui| {
                            let mut kinds: Vec<(&str, i64)> = Vec::new();
                            for (key, label) in [
                                ("ppt", "演示"),
                                ("intro", "介绍"),
                                ("video", "视频"),
                                ("pdf", "文档"),
                                ("word", "Word"),
                                ("excel", "Excel"),
                                ("model3d", "3D"),
                                ("link", "链接"),
                                ("photo", "照片"),
                            ] {
                                let n = materials
                                    .iter()
                                    .filter(|m| s(m, "kind") == key)
                                    .count() as i64;
                                if n > 0 {
                                    kinds.push((label, n));
                                }
                            }
                            chip(
                                ui,
                                &craft_i18n::fmt(
                                    tr("{n} 个材料"),
                                    &[("n", &materials.len().to_string())],
                                ),
                                palette_color(CHIP_GRAY_FG),
                                CHIP_GRAY_BG,
                            );
                            for (label, n) in kinds {
                                chip(
                                    ui,
                                    &format!("{n} {}", tr(label)),
                                    palette_color(CHIP_GRAY_FG),
                                    CHIP_GRAY_BG,
                                );
                            }
                            let fid = s(&product, "folder_id");
                            let folder_chip = if fid.is_empty() {
                                tr("未分组").to_string()
                            } else {
                                self.product_folder_name(&fid)
                            };
                            chip(
                                ui,
                                &folder_chip,
                                palette_color(CHIP_GRAY_FG),
                                CHIP_GRAY_BG,
                            );
                            if s(&product, "origin") == "admin" {
                                pd_cloud_tag(ui);
                            }
                        });
                        if editable {
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if btn_default(ui, tr("编辑信息")).clicked() {
                                    st.name_draft = s(&product, "name");
                                    st.intro_draft = s(&product, "intro");
                                    st.info_editing = true;
                                }
                                if cover_ref.starts_with("img:")
                                    && text_action(
                                        ui,
                                        tr("移除产品图片"),
                                        palette_color(TEXT_WEAK),
                                        12.0,
                                    )
                                {
                                    if self.pd_set_cover(&pid, "") {
                                        self.pd_reload_detail(st);
                                        self.msg = "产品图片已移除".into();
                                    }
                                }
                            });
                        }
                    }
                });
            });
            ui.add_space(18.0);

            // ---- materials card wall ----
            ui.horizontal(|ui| {
                ui.label(mini_title_text(format!(
                    "{}（{}）",
                    tr("相关材料"),
                    materials.len()
                )));
                if editable {
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if btn_default(ui, tr("添加材料")).clicked() {
                                st.add_mat_open = true;
                            }
                        },
                    );
                }
            });
            ui.add_space(8.0);
            let wall_w = ui.available_width().max(1.0);
            // Folder sections (file tree, 2026-12-13):
            // unfiled first, then folders in tree order;
            // the display face hides empty folders, the
            // edit face shows them for organizing; a
            // filter anchor narrows to its subtree.
            let folders = st.detail["material_folders"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let mut ordered: Vec<(String, String, usize)> = Vec::new();
            fn walk_folders(
                folders: &[Value],
                parent: &str,
                depth: usize,
                out: &mut Vec<(String, String, usize)>,
            ) {
                for f in folders.iter().filter(|f| s(f, "parent_id") == parent) {
                    out.push((s(f, "id"), s(f, "name"), depth));
                    walk_folders(folders, &s(f, "id"), depth + 1, out);
                }
            }
            walk_folders(&folders, "", 0, &mut ordered);
            let subtree: Option<std::collections::HashSet<String>> =
                match &st.mat_folder_filter {
                    Some(fid) if !fid.is_empty() => {
                        let mut set = std::collections::HashSet::new();
                        let mut stack = vec![fid.clone()];
                        while let Some(cur) = stack.pop() {
                            if set.insert(cur.clone()) {
                                for f in folders.iter().filter(|f| s(f, "parent_id") == cur) {
                                    stack.push(s(f, "id"));
                                }
                            }
                        }
                        Some(set)
                    }
                    _ => None,
                };
            let mut sections: Vec<(String, String, usize, Vec<Value>)> = Vec::new();
            let unfiled: Vec<Value> = materials
                .iter()
                .filter(|m| s(m, "folder_id").is_empty())
                .cloned()
                .collect();
            let show_unfiled = match &st.mat_folder_filter {
                None => true,
                Some(fid) => fid.is_empty(),
            };
            if show_unfiled && (editable || !unfiled.is_empty()) {
                sections.push((String::new(), tr("未分组").to_string(), 0, unfiled));
            }
            for (fid, name, depth) in &ordered {
                if let Some(set) = &subtree {
                    if !set.contains(fid) {
                        continue;
                    }
                }
                if matches!(&st.mat_folder_filter, Some(f) if f.is_empty()) {
                    continue;
                }
                let rows: Vec<Value> = materials
                    .iter()
                    .filter(|m| &s(m, "folder_id") == fid)
                    .cloned()
                    .collect();
                if editable || !rows.is_empty() {
                    sections.push((fid.clone(), name.clone(), *depth, rows));
                }
            }
            if materials.is_empty() && sections.iter().all(|(_, _, _, r)| r.is_empty()) {
                if editable {
                    let (_rect, want_new, _want_import) =
                        empty_placeholder_card(ui, wall_w, tr("添加材料"), None);
                    if want_new {
                        st.add_mat_open = true;
                    }
                } else {
                    ui.label(
                        egui::RichText::new(tr("暂无材料"))
                            .size(12.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
            }
            let mat_order: Vec<String> = sections
                .iter()
                .flat_map(|(_, _, _, rows)| {
                    rows.iter().map(|m| s(m, "id")).collect::<Vec<_>>()
                })
                .collect();
            let scroll_target = st.mat_folder_scroll.take();
            if matches!(scroll_target, Some(None)) {
                ui.scroll_to_cursor(Some(egui::Align::TOP));
            }
            let material_top = ui.cursor().top();
            // The cross-folder drag seat (user report
            // 2026-12-24, the #20 / #30 caliber): the
            // placeholder carries its target folder, the
            // source section collapses and the target
            // section opens the slots — empty folders and
            // the unfiled section land too, and a spanning
            // batch re-homes whole. The tree rows keep
            // their filing drop beside it: the pointer
            // over the tree is outside this wall's clip
            // and left of its blocks, so the seat
            // withdraws and a release there files through
            // the tree alone.
            let dragged: Vec<String> = if editable {
                st.mat_press
                    .as_ref()
                    .filter(|seat| seat.armed())
                    .map(|seat| seat.ids.clone())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let section_id_list: Vec<(Option<String>, Vec<String>)> =
                sections
                    .iter()
                    .map(|(fid, _, _, rows)| {
                        (
                            if fid.is_empty() {
                                None
                            } else {
                                Some(fid.clone())
                            },
                            rows.iter().map(|m| s(m, "id")).collect(),
                        )
                    })
                    .collect();
            let drag_key = format!("materials-wall:{pid}");
            let drag_frame = if !dragged.is_empty() {
                pd_drag_wall_begin(
                    ui,
                    &drag_key,
                    &dragged,
                    &section_id_list,
                    |folder| {
                        section_id_list.iter().any(|(f, _)| f == folder)
                    },
                )
            } else {
                pd_drag_wall_idle(ui, &drag_key);
                PdDragWallFrame::default()
            };
            let mut mat_cards: Vec<(String, Option<String>, egui::Rect)> =
                Vec::new();
            let mut mat_blocks: Vec<(Option<String>, egui::Rect)> = Vec::new();
            let mut placeholder_rects: Vec<egui::Rect> = Vec::new();
            for (fid, name, depth, rows) in &sections {
                let folder = if fid.is_empty() {
                    None
                } else {
                    Some(fid.clone())
                };
                let hdr = group_header(ui, name, None, *depth, |_| {});
                let mut block = hdr;
                if matches!(&scroll_target, Some(Some(want)) if want == fid) {
                    ui.scroll_to_rect(hdr, Some(egui::Align::TOP));
                }
                let slots = pd_drag_slots(
                    rows,
                    &dragged,
                    drag_frame.shown.as_ref(),
                    &folder,
                );
                if slots.is_empty() {
                    // A truly empty section keeps its
                    // label (its block still lands a drag);
                    // a source section the seat emptied
                    // collapses to its header alone.
                    if rows.is_empty() {
                        ui.label(
                            egui::RichText::new(tr("空文件夹"))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                        block.max.y = block.max.y.max(ui.cursor().top());
                    }
                    ui.add_space(8.0);
                    mat_blocks.push((folder, block));
                    continue;
                }
                let (columns, width) = card_grid(wall_w);
                let prev_spacing = ui.spacing().item_spacing;
                ui.spacing_mut().item_spacing = egui::Vec2::splat(CARD_GAP);
                let card_h = card_height(width);
                for row in slots.chunks(columns.max(1)) {
                    ui.horizontal_top(|ui| {
                        for slot in row {
                            match slot {
                                Some(m) => {
                                    let mid = s(m, "id");
                                    let pos = materials
                                        .iter()
                                        .position(|x| s(x, "id") == mid)
                                        .unwrap_or(0);
                                    let rect =
                                        if drag_frame.shown.is_some() {
                                            let this = &mut *self;
                                            let st_ref = &mut *st;
                                            let (rect, _) = dragfloat_slot(
                                                ui,
                                                egui::vec2(width, card_h),
                                                &mid,
                                                |ui| {
                                                    this.pd_material_card(
                                                        ui, st_ref, m,
                                                        editable, pos,
                                                        width, &mat_order,
                                                    )
                                                },
                                            );
                                            rect
                                        } else {
                                            self.pd_material_card(
                                                ui, st, m, editable, pos,
                                                width, &mat_order,
                                            );
                                            st.mat_rects
                                                .get(&mid)
                                                .copied()
                                                .unwrap_or(egui::Rect::NOTHING)
                                        };
                                    mat_cards.push((
                                        mid,
                                        folder.clone(),
                                        rect,
                                    ));
                                    block.max.y =
                                        block.max.y.max(rect.bottom());
                                }
                                None => {
                                    let rect =
                                        dragfloat_placeholder_slot(
                                            ui,
                                            egui::vec2(width, card_h),
                                        );
                                    placeholder_rects.push(rect);
                                    block.max.y =
                                        block.max.y.max(rect.bottom());
                                }
                            }
                        }
                    });
                }
                ui.spacing_mut().item_spacing = prev_spacing;
                ui.add_space(8.0);
                mat_blocks.push((folder, block));
            }
            pd_drag_wall_geometry(
                ui,
                &drag_key,
                mat_cards.clone(),
                mat_blocks.clone(),
                placeholder_rects,
            );
            // The materials insertion-seam seat (S4
            // partitioned seat, edit face only): gap click
            // locates, hover previews, empty folders seat
            // their append seam. List identity for the
            // paste dispatch (S3): Other +
            // "product-materials:{product_id}:{folder_id}"
            // (bare suffix = 未分组; identity never depends
            // on a card, so paste into an empty folder
            // files there).
            if editable {
                let fallback = if mat_blocks.is_empty() {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(wall_w, 28.0),
                        egui::Sense::hover(),
                    );
                    Some((
                        crate::page_ref_state::ListId::new(
                            crate::page_ref_state::WorkspaceKind::Other,
                            format!("product-materials:{pid}:"),
                        ),
                        rect,
                    ))
                } else {
                    None
                };
                let mat_cfg = PartitionedSeamConfig {
                    kind: crate::page_ref_state::WorkspaceKind::Other,
                    key_prefix: format!("product-materials:{pid}:"),
                    fallback,
                };
                if matches!(&st.mat_press, Some(p) if p.armed()) {
                    if let Some(seat) = st.mat_press.clone() {
                        // The float is the card itself,
                        // inside the wall clip only (the
                        // tree's drop rows stay uncovered).
                        self.pd_paint_material_float(
                            ui, st, &materials, &seat,
                        );
                        // The landing reads (folder,
                        // before): re-file the batch
                        // through the tree rows' PATCH
                        // channel, then seat in the flat
                        // sort order (its semantics
                        // unchanged — in front of a
                        // target-section card, or at the
                        // list end for a section append,
                        // which is last within that
                        // section once the folder is
                        // written). The folder write
                        // stands even when the flat order
                        // does not move.
                        if let Some((folder, before)) =
                            drag_frame.drop.clone()
                        {
                            let current: Vec<String> = materials
                                .iter()
                                .map(|m| s(m, "id"))
                                .collect();
                            let target =
                                folder.clone().unwrap_or_default();
                            let mut patched = false;
                            let mut failure: Option<String> = None;
                            for mid in &seat.ids {
                                let cur = materials
                                    .iter()
                                    .find(|m| s(m, "id") == *mid)
                                    .map(|m| s(m, "folder_id"))
                                    .unwrap_or_default();
                                if cur == target {
                                    continue;
                                }
                                match self.call_work(
                                    "PATCH",
                                    &format!(
                                        "/v1/products/{pid}/materials/{mid}"
                                    ),
                                    Some(json!({ "folder_id": target })),
                                ) {
                                    Ok(_) => patched = true,
                                    Err(e) => {
                                        failure = Some(e);
                                        break;
                                    }
                                }
                            }
                            if let Some(e) = failure {
                                if patched {
                                    self.pd_reload_detail(st);
                                }
                                self.msg =
                                    format!("移动材料失败：{e}");
                            } else {
                                let reseat = reorder_next(
                                    &current,
                                    &seat.ids,
                                    before.as_deref(),
                                )
                                .is_some();
                                let ok = self.reorder(
                                    &format!("product-materials:{pid}"),
                                    &current,
                                    &seat.ids,
                                    before.as_deref(),
                                );
                                if patched || ok {
                                    self.pd_reload_detail(st);
                                }
                                if reseat && !ok {
                                    // The reorder's own
                                    // failure message stands.
                                } else if patched || ok {
                                    self.msg = format!(
                                        "已移动 {} 个材料",
                                        seat.ids.len()
                                    );
                                }
                            }
                        }
                    }
                } else {
                    let located = partitioned_seam_seat(
                        ui,
                        &mat_cards,
                        &mat_blocks,
                        &[],
                        &mat_cfg,
                        &mut self.page_ref.target,
                    );
                    let blank = !located && wall_click_points(ui).is_some_and(|(start, end)| {
                        [start, end].iter().all(|pos| {
                            pos.y >= material_top && pos.y < ui.cursor().top()
                                && !mat_cards.iter().any(|(_, _, r)| r.contains(*pos))
                        })
                    });
                    if located || blank {
                        clear_wall_selection(ui, &mut st.mat_selected, &mut st.mat_multi);
                        if blank {
                            self.page_ref.target.clear();
                        }
                    }
                }
            }

            // ---- danger zone, weakened at the foot ----
            if editable {
                ui.add_space(28.0);
                ui.horizontal(|ui| {
                    if text_action(ui, tr("删除产品"), palette_color(TEXT_WEAK), 12.0) {
                        st.confirm_delete_product = true;
                    }
                });
                if st.confirm_delete_product {
                    let title = format!("{}「{}」？", tr("删除产品"), s(&product, "name"));
                    match crate::modal_kit::confirm(
                        ui.ctx(),
                        egui::Id::new("product-delete"),
                        crate::modal_kit::ConfirmSpec::danger(
                            &title,
                            tr("该产品将被删除（本地副本进回收站可恢复）。"),
                            tr("删除"),
                        ),
                    ) {
                        crate::modal_kit::ConfirmOutcome::Confirmed => {
                            st.confirm_delete_product = false;
                            // A local copy deletes into the
                            // trash (recoverable); a server
                            // row keeps its delete route.
                            let result = if st.detail["local"] == true {
                                self.call_work(
                                    "POST",
                                    "/v1/trash",
                                    Some(json!({
                                        "kind": "product",
                                        "object_id": pid,
                                    })),
                                )
                            } else {
                                self.call_work(
                                    "POST",
                                    &format!("/v1/products/{pid}/delete"),
                                    Some(json!({})),
                                )
                            };
                            match result {
                                Ok(_) => {
                                    self.products.stale = true;
                                    self.trash.loaded = false;
                                    self.msg =
                                        "产品已移入回收站，可恢复".into();
                                    close = true;
                                }
                                Err(e) => self.msg = format!("删除产品失败：{e}"),
                            }
                        }
                        crate::modal_kit::ConfirmOutcome::Cancelled => {
                            st.confirm_delete_product = false;
                        }
                        _ => {}
                    }
                }
            }
        });
        });
        });

        // ---- folder name modal (new / rename) ----
        if editable {
            if let Some((mode, target)) = st.folder_name_open.clone() {
                let title = if mode == "rename" {
                    tr("重命名文件夹")
                } else {
                    tr("新建文件夹")
                };
                let dialog = crate::modal_kit::show(
                    ui.ctx(),
                    crate::modal_kit::ModalSpec::new(
                        egui::Id::new("product-material-folder-name"),
                        title,
                        ChromeIcon::Folder,
                    )
                    .width(360.0),
                    |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut st.folder_name_draft)
                                .hint_text(tr("文件夹名称"))
                                .desired_width(ui.available_width()),
                        );
                        ui.add_space(10.0);
                        if q_primary_button(ui, tr("确定")).clicked() {
                            let name = st.folder_name_draft.trim().to_string();
                            if name.is_empty() {
                                self.msg = "文件夹名称不能为空".into();
                            } else {
                                let result = if mode == "rename" {
                                    self.call_work(
                                        "PATCH",
                                        &format!(
                                            "/v1/products/{pid}/material-folders/{target}"
                                        ),
                                        Some(json!({ "name": name })),
                                    )
                                } else {
                                    self.call_work(
                                        "POST",
                                        &format!("/v1/products/{pid}/material-folders"),
                                        Some(json!({
                                            "parent_id": target,
                                            "name": name,
                                        })),
                                    )
                                };
                                match result {
                                    Ok(_) => {
                                        st.folder_name_open = None;
                                        self.pd_reload_detail(st);
                                    }
                                    Err(e) => {
                                        self.msg = format!("文件夹操作失败：{e}")
                                    }
                                }
                            }
                        }
                    },
                );
                if dialog.should_close() {
                    st.folder_name_open = None;
                }
            }
        }

        // ---- add-material standard modal ----
        if editable && st.add_mat_open {
            let dialog = crate::modal_kit::show(
                ui.ctx(),
                crate::modal_kit::ModalSpec::new(
                    egui::Id::new("product-add-material"),
                    tr("添加材料"),
                    ChromeIcon::Product,
                )
                .width(560.0),
                |ui| {
                    if let Some(next) = segmented(
                        ui,
                        &[
                            "演示 / 索引",
                            "产品介绍",
                            "视频",
                            "PDF",
                            "Word",
                            "Excel",
                            "3D 模型",
                            "网址",
                            "照片",
                        ],
                        st.mat_tab,
                    ) {
                        st.mat_tab = next;
                    }
                    ui.add_space(10.0);
                    egui::ScrollArea::vertical()
                        .max_height(420.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| match st.mat_tab {
                            0 => self.pd_add_ppt(ui, st),
                            1 => self.pd_add_intro(ui, st),
                            2 => self.pd_add_file(ui, st, "video"),
                            3 => self.pd_add_pdf(ui, st),
                            4 => self.pd_add_file(ui, st, "word"),
                            5 => self.pd_add_file(ui, st, "excel"),
                            6 => self.pd_add_file(ui, st, "model3d"),
                            7 => self.pd_add_link(ui, st),
                            _ => self.pd_add_photos(ui, st),
                        });
                },
            );
            if dialog.should_close() {
                st.add_mat_open = false;
            }
        }

        // ---- in-app PDF preview modal (existing
        // PdfCraft renderer seat) ----
        if self
            .pdf_view
            .as_ref()
            .map(|v| v.att_id.starts_with("pd:"))
            .unwrap_or(false)
        {
            let (filename, note, page, pages, tex) = {
                let v = self.pdf_view.as_ref().unwrap();
                (
                    v.filename.clone(),
                    v.note.clone(),
                    v.page,
                    v.pages,
                    v.tex.clone(),
                )
            };
            let mut flip: Option<usize> = None;
            let dialog = crate::modal_kit::show(
                ui.ctx(),
                crate::modal_kit::ModalSpec::new(
                    egui::Id::new("product-pdf-preview"),
                    &filename,
                    ChromeIcon::Pdf,
                )
                .width(880.0),
                |ui| {
                    if let Some(tex) = &tex {
                        let avail = ui.available_width();
                        let [tw, th] = tex.size();
                        let h = avail * th as f32 / tw.max(1) as f32;
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(avail, h.min(560.0)),
                            egui::Sense::hover(),
                        );
                        ui.painter().image(
                            tex.id(),
                            rect,
                            egui::Rect::from_min_max(
                                egui::pos2(0.0, 0.0),
                                egui::pos2(1.0, 1.0),
                            ),
                            egui::Color32::WHITE,
                        );
                    } else {
                        ui.label(
                            egui::RichText::new(if note.is_empty() {
                                tr("正在加载…")
                            } else {
                                &note
                            })
                            .size(13.0)
                            .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if btn_default(ui, tr("上一页")).clicked() && page > 0 {
                            flip = Some(page - 1);
                        }
                        ui.label(format!(
                            "{} / {}",
                            if pages == 0 { 0 } else { page + 1 },
                            pages
                        ));
                        if btn_default(ui, tr("下一页")).clicked() && page + 1 < pages {
                            flip = Some(page + 1);
                        }
                    });
                },
            );
            if let Some(page) = flip {
                self.pdf_flip(page);
            }
            if dialog.should_close() {
                self.pdf_view = None;
            }
        }

        // ---- intro material reading / editing modal ----
        if let Some(mid) = st.intro_open.clone() {
            let title = if st.intro_title_draft.trim().is_empty() {
                tr("产品介绍").to_string()
            } else {
                st.intro_title_draft.clone()
            };
            let dialog = crate::modal_kit::show(
                ui.ctx(),
                crate::modal_kit::ModalSpec::new(
                    egui::Id::new("product-intro-material"),
                    &title,
                    ChromeIcon::Notes,
                )
                .width(640.0),
                |ui| {
                    if editable {
                        ui.add(
                            egui::TextEdit::singleline(&mut st.intro_title_draft)
                                .hint_text(tr("介绍标题"))
                                .desired_width(ui.available_width()),
                        );
                        ui.add_space(8.0);
                        ui.add(
                            egui::TextEdit::multiline(&mut st.intro_body_draft)
                                .hint_text(tr("产品介绍正文"))
                                .desired_width(ui.available_width())
                                .desired_rows(14),
                        );
                        ui.add_space(10.0);
                        if q_primary_button(ui, tr("保存介绍")).clicked() {
                            match self.call_work(
                                "PATCH",
                                &format!("/v1/products/{pid}/materials/{mid}"),
                                Some(json!({
                                    "title": st.intro_title_draft.trim(),
                                    "body": st.intro_body_draft,
                                })),
                            ) {
                                Ok(_) => {
                                    st.intro_open = None;
                                    self.pd_reload_detail(st);
                                    self.msg = "产品介绍已保存".into();
                                }
                                Err(e) => self.msg = format!("保存介绍失败：{e}"),
                            }
                        }
                    } else {
                        egui::ScrollArea::vertical()
                            .max_height(520.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if st.intro_body_draft.trim().is_empty() {
                                    ui.label(
                                        egui::RichText::new(tr("暂无介绍正文"))
                                            .size(13.0)
                                            .color(palette_color(TEXT_WEAK)),
                                    );
                                } else {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&st.intro_body_draft)
                                                .size(14.0),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                    }
                },
            );
            if dialog.should_close() {
                st.intro_open = None;
            }
        }

        // ---- photo album viewer (line C): the open
        // photo large, prev / next walking the
        // product's photo materials in wall order
        // (the order the user sorted them into).
        if let Some(mid) = st.photo_open.clone() {
            let photos: Vec<Value> = materials
                .iter()
                .filter(|m| s(m, "kind") == "photo")
                .cloned()
                .collect();
            match photos.iter().position(|m| s(m, "id") == mid) {
                None => st.photo_open = None,
                Some(idx) => {
                    let cur = photos[idx].clone();
                    let title = {
                        let name = s(&cur, "title");
                        if name.is_empty() {
                            qimu_core::store_misc::product_material_display_path(
                                &s(&cur, "path"),
                            )
                        } else {
                            name
                        }
                    };
                    let tex = qimu_core::store_misc::product_material_blob_ref(
                        &s(&cur, "path"),
                    )
                    .and_then(|(hash, _)| self.product_image_thumb(&hash));
                    let mut flip: Option<usize> = None;
                    let mut open_external = false;
                    let dialog = crate::modal_kit::show(
                        ui.ctx(),
                        crate::modal_kit::ModalSpec::new(
                            egui::Id::new("product-photo-album"),
                            &title,
                            ChromeIcon::Thumbs,
                        )
                        .width(880.0),
                        |ui| {
                            if let Some(tex) = &tex {
                                let avail = ui.available_width();
                                let [tw, th] = tex.size();
                                let scale = (avail / tw.max(1) as f32)
                                    .min(560.0 / th.max(1) as f32)
                                    .min(1.0);
                                let size = egui::vec2(
                                    tw as f32 * scale,
                                    th as f32 * scale,
                                );
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(avail, size.y),
                                    egui::Sense::hover(),
                                );
                                let img_rect = egui::Rect::from_center_size(
                                    rect.center(),
                                    size,
                                );
                                ui.painter().image(
                                    tex.id(),
                                    img_rect,
                                    egui::Rect::from_min_max(
                                        egui::pos2(0.0, 0.0),
                                        egui::pos2(1.0, 1.0),
                                    ),
                                    egui::Color32::WHITE,
                                );
                            } else {
                                ui.label(
                                    egui::RichText::new(tr("正在加载…"))
                                        .size(13.0)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            }
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if btn_default(ui, tr("上一张")).clicked()
                                    && photos.len() > 1
                                {
                                    flip = Some(
                                        (idx + photos.len() - 1) % photos.len(),
                                    );
                                }
                                ui.label(format!(
                                    "{} / {}",
                                    idx + 1,
                                    photos.len()
                                ));
                                if btn_default(ui, tr("下一张")).clicked()
                                    && photos.len() > 1
                                {
                                    flip = Some((idx + 1) % photos.len());
                                }
                                if btn_default(ui, tr("用系统程序打开")).clicked() {
                                    open_external = true;
                                }
                            });
                        },
                    );
                    if let Some(next) = flip {
                        let target = photos[next].clone();
                        let _ = self.pd_material_file(st, &target);
                        st.photo_open = Some(s(&target, "id"));
                    }
                    if open_external {
                        match self.pd_material_file(st, &cur) {
                            Ok(path) => {
                                if let Err(e) = spawn_open(&path) {
                                    self.msg = format!("打开文件失败：{e}");
                                }
                            }
                            Err(e) => self.msg = e,
                        }
                    }
                    if dialog.should_close() {
                        st.photo_open = None;
                    }
                }
            }
        }
        close
    }

    /// The product's material file tree (user ruling
    /// 2026-12-13): the everyday file-manager left rail —
    /// 全部材料 / 未分组 / nestable folders with counts,
    /// single click scrolls the card wall to the folder's
    /// section, double click filters to its subtree (the
    /// site-wide left-tree caliber). The edit face adds
    /// 新建文件夹 and the folder right-click menu
    /// （新建子文件夹 / 重命名 / 删除文件夹 — delete lifts
    /// children and materials to the parent); a material
    /// card dragged onto a row files it there. The display
    /// face hides empty folders here too.
    fn pd_mat_tree(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut ProductDetailState,
        materials: &[Value],
        editable: bool,
    ) {
        let pid = st.product_id.clone();
        let folders = st.detail["material_folders"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(mini_title_text(tr("材料文件")));
            if editable {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.small_icon_button(ui, ChromeIcon::FolderPlus, tr("新建文件夹")) {
                        st.folder_name_draft.clear();
                        st.folder_name_open = Some(("new".to_string(), String::new()));
                    }
                });
            }
        });
        ui.add_space(6.0);
        let count_of = |fid: &str| {
            materials
                .iter()
                .filter(|m| s(m, "folder_id") == fid)
                .count()
        };
        // One tree row; returns nothing, acts on st/self.
        // (A closure cannot borrow both, so rows are a
        // small inline block per call site below through
        // this macro-shaped helper fn on App.)
        self.pd_mat_tree_row(
            ui, st, &pid, "", tr("全部材料"), materials.len(), 0, false, editable, true,
        );
        let unfiled = count_of("");
        if editable || unfiled > 0 {
            self.pd_mat_tree_row(
                ui, st, &pid, "", tr("未分组"), unfiled, 0, false, editable, false,
            );
        }
        fn walk(
            app: &mut App,
            ui: &mut egui::Ui,
            st: &mut ProductDetailState,
            pid: &str,
            folders: &[Value],
            materials: &[Value],
            parent: &str,
            depth: usize,
            editable: bool,
        ) {
            for f in folders.iter().filter(|f| s(f, "parent_id") == parent) {
                let fid = s(f, "id");
                let direct = materials
                    .iter()
                    .filter(|m| s(m, "folder_id") == fid)
                    .count();
                let has_children = folders.iter().any(|c| s(c, "parent_id") == fid);
                // Display face: empty folders (no materials
                // in the whole subtree) stay hidden.
                if !editable {
                    let mut stack = vec![fid.clone()];
                    let mut any = false;
                    while let Some(cur) = stack.pop() {
                        if materials.iter().any(|m| s(m, "folder_id") == cur) {
                            any = true;
                            break;
                        }
                        for c in folders.iter().filter(|c| s(c, "parent_id") == cur) {
                            stack.push(s(c, "id"));
                        }
                    }
                    if !any {
                        continue;
                    }
                }
                app.pd_mat_tree_row(
                    ui,
                    st,
                    pid,
                    &fid,
                    &s(f, "name"),
                    direct,
                    depth,
                    has_children,
                    editable,
                    false,
                );
                if !st.mat_folder_collapsed.contains(&fid) {
                    walk(app, ui, st, pid, folders, materials, &fid, depth + 1, editable);
                }
            }
        }
        walk(self, ui, st, &pid, &folders, materials, "", 0, editable);
        if matches!(&st.mat_press, Some(p) if p.armed()) {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(tr("拖到文件夹上松开即可归档"))
                    .size(11.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            // No release retire here (line B): the tree
            // renders before the wall, and clearing on
            // release starved the wall's reorder resolve
            // of its drop frame. The seat retires in
            // pd_detail's housekeeping, a frame after the
            // resolves have read it.
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pd_mat_tree_row(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut ProductDetailState,
        pid: &str,
        fid: &str,
        name: &str,
        count: usize,
        depth: usize,
        has_children: bool,
        editable: bool,
        is_all: bool,
    ) {
        let selected = if is_all {
            st.mat_folder_filter.is_none()
        } else {
            st.mat_folder_filter.as_deref() == Some(fid)
        };
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 26.0),
            egui::Sense::click(),
        );
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, 6.0, palette_color(PRESSED_BG));
        } else if resp.hovered() {
            painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
        }
        if matches!(&st.mat_press, Some(p) if p.armed()) && !is_all && resp.hovered() {
            painter.rect_stroke(
                rect,
                6.0,
                egui::Stroke::new(1.5, ACCENT_DEEP),
                egui::StrokeKind::Inside,
            );
        }
        let mut x = rect.min.x + 6.0 + depth as f32 * 15.0;
        if has_children {
            let chev = egui::Rect::from_min_size(
                egui::pos2(x, rect.center().y - 7.0),
                egui::vec2(14.0, 14.0),
            );
            let collapsed = st.mat_folder_collapsed.contains(fid);
            ChromeIcons.paint(
                ui,
                if collapsed {
                    ChromeIcon::ChevronRight
                } else {
                    ChromeIcon::ChevronDown
                },
                chev.center(),
                12.0,
                palette_color(ICON_TINT),
            );
            x += 16.0;
            if ui
                .interact(chev, ui.id().with(("pd-mat-chev", fid)), egui::Sense::click())
                .clicked()
            {
                if collapsed {
                    st.mat_folder_collapsed.remove(fid);
                } else {
                    st.mat_folder_collapsed.insert(fid.to_string());
                }
            }
        } else if !is_all {
            x += 16.0;
        }
        ChromeIcons.paint(
            ui,
            if is_all {
                ChromeIcon::All
            } else {
                ChromeIcon::Folder
            },
            egui::pos2(x + 7.0, rect.center().y),
            14.0,
            palette_color(ICON_TINT),
        );
        painter.text(
            egui::pos2(x + 20.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            name,
            egui::FontId::proportional(12.5),
            palette_color(TEXT_MAIN),
        );
        painter.text(
            egui::pos2(rect.max.x - 6.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            count.to_string(),
            egui::FontId::proportional(11.0),
            palette_color(TEXT_WEAK),
        );
        // Drop target: a dragged material released over
        // this row files under it (unfiled row = '').
        if editable
            && !is_all
            && matches!(&st.mat_press, Some(p) if p.armed())
        {
            let released = ui.input(|i| i.pointer.any_released());
            let over = ui
                .input(|i| i.pointer.hover_pos())
                .map(|pos| rect.contains(pos))
                .unwrap_or(false);
            if released && over {
                if let Some(seat) = st.mat_press.take() {
                    let mut failure: Option<String> = None;
                    for mid in &seat.ids {
                        if let Err(e) = self.call_work(
                            "PATCH",
                            &format!("/v1/products/{pid}/materials/{mid}"),
                            Some(json!({ "folder_id": fid })),
                        ) {
                            failure = Some(e);
                            break;
                        }
                    }
                    match failure {
                        None => {
                            self.pd_reload_detail(st);
                            self.msg = "材料已归档到文件夹".into();
                        }
                        Some(e) => self.msg = format!("移动材料失败：{e}"),
                    }
                }
            }
        }
        if resp.double_clicked() {
            if is_all {
                st.mat_folder_filter = None;
                st.mat_folder_scroll = Some(None);
            } else {
                st.mat_folder_filter = Some(fid.to_string());
                st.mat_folder_scroll = Some(Some(fid.to_string()));
            }
        } else if resp.clicked() {
            if is_all {
                st.mat_folder_filter = None;
                st.mat_folder_scroll = Some(None);
            } else if st.mat_folder_filter.is_some() {
                // Dual-state tree (user ruling 2026-12-04):
                // in the filter state a single click on
                // any folder exits the filter and locates
                // that folder's section on the full wall.
                st.mat_folder_filter = None;
                st.mat_folder_scroll = Some(Some(fid.to_string()));
            } else {
                // Single click locates only — the wall
                // keeps every section (no filtering).
                st.mat_folder_scroll = Some(Some(fid.to_string()));
            }
        }
        if editable && !is_all && !fid.is_empty() {
            resp.context_menu(|ui| {
                prepare_context_menu(ui, 176.0);
                if context_row(ui, tr("新建子文件夹"), true, MenuTone::Normal).clicked() {
                    st.folder_name_draft.clear();
                    st.folder_name_open = Some(("new".to_string(), fid.to_string()));
                    ui.close();
                }
                if context_row(ui, tr("重命名"), true, MenuTone::Normal).clicked() {
                    st.folder_name_draft = name.to_string();
                    st.folder_name_open = Some(("rename".to_string(), fid.to_string()));
                    ui.close();
                }
                if context_row(ui, tr("删除文件夹"), true, MenuTone::Danger).clicked() {
                    match self.call_work(
                        "POST",
                        &format!("/v1/products/{pid}/material-folders/{fid}/delete"),
                        Some(json!({})),
                    ) {
                        Ok(_) => {
                            if st.mat_folder_filter.as_deref() == Some(fid) {
                                st.mat_folder_filter = None;
                            }
                            self.pd_reload_detail(st);
                            self.msg = "文件夹已删除，内容已上移".into();
                        }
                        Err(e) => self.msg = format!("删除文件夹失败：{e}"),
                    }
                    ui.close();
                }
            });
        }
    }

    /// One material as a standard card (detail redesign
    /// 2026-12-13): a ppt material's cover is its
    /// presented version's first page, pdf / link wear
    /// their glyph on the cover ground; the tag row
    /// carries the kind, the borrowed review mark and the
    /// switch disposition. Single click selects, double
    /// click opens (the site-wide card gesture); 打开 /
    /// 删除 keep their explicit seats in the body.
    fn pd_material_card(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut ProductDetailState,
        m: &Value,
        editable: bool,
        pos: usize,
        width: f32,
        order: &[String],
    ) {
        let kind = s(m, "kind");
        let view_lang = st.view_lang.clone();
        let present = if view_lang.is_some() {
            st.lang_present
                .as_ref()
                .and_then(|list| list.get(pos).cloned())
        } else {
            None
        };
        let (icon, standing, caption) = match kind.as_str() {
            "ppt" => {
                let (standing, presented) = match s(m, "ref_kind").as_str() {
                    "module_index" => {
                        let name = self
                            .pd_canonical_indexes(st)
                            .iter()
                            .find(|ix| s(ix, "id") == s(m, "ref_id"))
                            .map(|ix| s(ix, "name"))
                            .unwrap_or_else(|| s(m, "ref_id"));
                        (name.clone(), name)
                    }
                    "module_version" | "showroom" => {
                        let t = s(m, "title");
                        let name = if t.is_empty() { s(m, "ref_id") } else { t };
                        (name.clone(), name)
                    }
                    _ => (s(m, "ref_id"), s(m, "ref_id")),
                };
                (ChromeIcon::Showroom, standing, presented)
            }
            "pdf" => (ChromeIcon::Pdf, qimu_core::store_misc::product_material_display_path(&s(m, "path")), qimu_core::store_misc::product_material_display_path(&s(m, "path"))),
            "video" => (ChromeIcon::Play, qimu_core::store_misc::product_material_display_path(&s(m, "path")), qimu_core::store_misc::product_material_display_path(&s(m, "path"))),
            "word" => (ChromeIcon::Doc, qimu_core::store_misc::product_material_display_path(&s(m, "path")), qimu_core::store_misc::product_material_display_path(&s(m, "path"))),
            "excel" => (ChromeIcon::Doc, qimu_core::store_misc::product_material_display_path(&s(m, "path")), qimu_core::store_misc::product_material_display_path(&s(m, "path"))),
            "model3d" => (ChromeIcon::Content, qimu_core::store_misc::product_material_display_path(&s(m, "path")), qimu_core::store_misc::product_material_display_path(&s(m, "path"))),
            "intro" => (ChromeIcon::Notes, s(m, "title"), s(m, "body")),
            "photo" => (ChromeIcon::Thumbs, qimu_core::store_misc::product_material_display_path(&s(m, "path")), qimu_core::store_misc::product_material_display_path(&s(m, "path"))),
            _ => (ChromeIcon::Link, s(m, "url"), s(m, "url")),
        };
        let title = {
            let t = s(m, "title");
            if t.is_empty() {
                caption.clone()
            } else if present.is_some() && t == standing {
                caption.clone()
            } else {
                t
            }
        };
        let pid = st.product_id.clone();
        let mid = s(m, "id");
        // The presented cover version + borrowed review
        // mark (the standing SR2-b read; under a switched
        // view the switch's presentation carries both).
        let (cover_vid, mat_mark, mat_ref_status, mat_ref_title) = if kind == "photo" {
            // The photo itself is the standard card's
            // cover (img:<hash> form, line C); the
            // product cover_ref is never touched.
            (
                qimu_core::store_misc::product_photo_cover_ref(&s(m, "path"))
                    .unwrap_or_default(),
                None,
                String::new(),
                String::new(),
            )
        } else if kind == "ppt" {
            match s(m, "ref_kind").as_str() {
                "module_index" | "module_version" | "showroom" => {
                    if let Some(p) = &present {
                        (p.cover_vid.clone(), p.review.clone(), String::new(), String::new())
                    } else {
                        match self.pd_canon_present(st, m) {
                            Some(v) => (
                                s(&v, "cover_vid"),
                                v.get("mark")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                                s(&v, "ref_status"),
                                s(&v, "ref_title"),
                            ),
                            None => (String::new(), None, String::new(), String::new()),
                        }
                    }
                }
                _ => {
                    let vid = present
                        .as_ref()
                        .map(|p| p.cover_vid.clone())
                        .filter(|v| !v.is_empty())
                        .unwrap_or_default();
                    let mark = if vid.is_empty() {
                        None
                    } else {
                        self.review_mark_source(&vid)
                    };
                    (vid, mark, String::new(), String::new())
                }
            }
        } else {
            (String::new(), None, String::new(), String::new())
        };
        // Line C-demo: a showroom reference presents by
        // the demo's current title (rename / re-publish
        // followed); the add-time snapshot stands only
        // when the demo no longer answers.
        let title = if mat_ref_title.is_empty() {
            title
        } else {
            mat_ref_title.clone()
        };
        let ref_invalid =
            !mat_ref_status.is_empty() && mat_ref_status != "live";
        let kind_label = match kind.as_str() {
            "ppt" => tr("演示"),
            "intro" => tr("产品介绍"),
            "video" => tr("视频"),
            "pdf" => tr("PDF"),
            "word" => tr("Word"),
            "excel" => tr("Excel"),
            "model3d" => tr("3D 模型"),
            "photo" => tr("照片"),
            _ => tr("网址"),
        };
        let selected = selection_contains(&st.mat_selected, &st.mat_multi, &mid);
        let signals = st.mat_rects.get(&mid).map(|rect| {
            std_card_signals(
                ui,
                *rect,
                ui.id().with(("product_material_card", mid.as_str())),
                egui::Sense::click_and_drag(),
            )
        });
        let mut want_open = false;
        let mut want_delete = false;
        let resp = self.std_card(
            ui,
            StdCard {
                width,
                title: &title,
                cover: &cover_vid,
                cover_page: 0,
                cover_lang: None,
                cover_presentation: None,
                selected,
                scope: None,
                variant: CardVariant::Normal,
                cut: self.page_ref.clipboard.is_cut(
                    crate::page_ref_state::ClipPayloadKind::Cards(crate::page_ref_state::ClipCardDomain::Material),
                    &mid,
                ),
            },
            |app, ui| {
                card_tag_row(ui, &CardTags::default(), |ui| {
                    chip(
                        ui,
                        kind_label,
                        palette_color(CHIP_GRAY_FG),
                        CHIP_GRAY_BG,
                    );
                    if let Some(src) = &mat_mark {
                        Self::paint_review_chip(ui, src);
                    }
                    if ref_invalid {
                        chip(
                            ui,
                            tr("引用已失效"),
                            egui::Color32::WHITE,
                            CHIP_RED_BG,
                        );
                    }
                    if let Some(p) = &present {
                        match p.mark {
                            Some(LangSwitchMark::Missing { scattered: false, marked }) => {
                                let mut tags = CardTags::from_fallbacks(p.fallback_languages.clone());
                                tags.missing = !marked;
                                card_tags(ui, &tags);
                                if marked {
                                    badge(ui, tr("已标缺译"), BadgeTone::Warn);
                                }
                            }
                            Some(LangSwitchMark::Missing {
                                scattered: true,
                                ..
                            }) => chip(
                                ui,
                                tr("对偶散居"),
                                palette_color(CHIP_GRAY_FG),
                                CHIP_GRAY_BG,
                            ),
                            Some(LangSwitchMark::Bound { backtracked: true }) => chip(
                                ui,
                                tr("旧版对偶"),
                                palette_color(CHIP_GRAY_FG),
                                CHIP_GRAY_BG,
                            ),
                            Some(LangSwitchMark::Unavailable) => chip(
                                ui,
                                tr("不在本地库"),
                                palette_color(CHIP_GRAY_FG),
                                CHIP_GRAY_BG,
                            ),
                            _ => {}
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if q_primary_button(ui, tr("打开")).clicked() {
                        want_open = true;
                    }
                    if editable && btn_default(ui, tr("删除")).clicked() {
                        want_delete = true;
                    }
                    let _ = app;
                });
            },
        );
        st.mat_rects.insert(mid.clone(), resp.response.rect);
        if cover_vid.is_empty() {
            ChromeIcons.paint(
                ui,
                icon,
                resp.inner.center(),
                36.0,
                palette_color(ICON_TINT),
            );
        }
        // The drag's initiation (line B): the shared
        // long-press seat replaces the movement-armed
        // drag_started -- 0.25s site-wide. The batch is
        // the effective selection across the whole wall
        // (2026-12-24): a selection spanning folders
        // travels whole; the tree rows file it, the wall
        // lands it at its (folder, before) seat
        // (pd_detail's resolve).
        if matches!(&st.mat_press, Some(seat) if seat.carries(&mid)) {
            paint_armed_wash(ui, resp.response.rect);
        }
        if editable && st.mat_press.is_none() {
            if let Some((origin, now)) = press_hit(ui, resp.response.rect) {
                let effective = effective_selection(&st.mat_selected, &st.mat_multi);
                let ids = dragged_set(&effective, order, &mid);
                st.mat_press = Some(CardDragSeat::new(
                    ids,
                    title.clone(),
                    origin,
                    resp.response.rect,
                    now,
                ));
            }
        }
        if let Some(signals) = &signals {
            if matches!(&st.mat_press, Some(seat) if seat.carries(&mid)) {
                // An armed drag owns this gesture.
            } else if signals.open {
                want_open = true;
            } else if signals.select {
                self.page_ref.target.activate_card(
                    crate::page_ref_state::ListId::product_materials(
                        &pid,
                        &s(m, "folder_id"),
                    ),
                    mid.clone(),
                );
                let mods = ui.input(|i| i.modifiers);
                apply_wall_select(
                    &mut st.mat_selected,
                    &mut st.mat_multi,
                    order,
                    &mid,
                    mods,
                );
            }
            // Right-click selects first (line S6), and a
            // dragged material released over this card
            // reorders in front of it through the unified
            // landing (line S8: own data, sort rewrite).
            if signals.response.secondary_clicked() {
                // Activation unconditional (library local
                // card caliber); selection reset only when
                // the card was unselected.
                self.page_ref.target.activate_card(
                    crate::page_ref_state::ListId::product_materials(&pid, &s(m, "folder_id")),
                    mid.clone(),
                );
                if !selected {
                    st.mat_selected = Some(mid.clone());
                    st.mat_multi.clear();
                }
            }
            // (The reorder drop resolves after the wall
            // render in pd_detail -- line B; the per-card
            // released-over check it replaces could only
            // seat in front of a card, never at a section
            // end, and the tree's release-clear starved
            // it of its drop frame.)
            {
                let editable = editable;
                let folders = st.detail["material_folders"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let folder_names: Vec<String> =
                    folders.iter().map(|f| s(f, "name")).collect();
                let mut move_items: Vec<CardMenuNode> =
                    vec![CardMenuNode::item(99, tr("未分组"))];
                for (i, name) in folder_names.iter().enumerate() {
                    move_items.push(CardMenuNode::item(100 + i, name));
                }
                let mut nodes = vec![CardMenuNode::item(0, tr("打开"))];
                if editable {
                    nodes.push(CardMenuNode::submenu(
                        tr("移动到文件夹"),
                        move_items,
                    ));
                }
                // The six-ability segment (line S6, base
                // 200): delete is the card body's own
                // confirm seat; a read-only material
                // greys it. Copy/cut/paste grey.
                nodes.extend(six_ability_nodes(
                    200,
                    SixAbility::new(
                        Some(true),
                        Some(true),
                        Some(self.clip_paste_compatible(
                            crate::page_ref_state::PasteFace::ProductDetail,
                        )),
                        Some(editable),
                    ),
                ));
                nodes.extend(seam_menu_nodes(
                    900,
                    self.clip_paste_compatible(
                        crate::page_ref_state::PasteFace::ProductDetail,
                    ),
                ));
                match card_context_menu(&signals.response, 200.0, &nodes) {
                    Some(n @ (900 | 901)) => {
                        let fid = s(m, "folder_id");
                        let group_ids: Vec<String> = st.detail["materials"]
                            .as_array()
                            .map(|rows| {
                                rows.iter()
                                    .filter(|x| s(x, "folder_id") == fid)
                                    .map(|x| s(x, "id"))
                                    .collect()
                            })
                            .unwrap_or_default();
                        locate_seam_before(
                            &mut self.page_ref.target,
                            crate::page_ref_state::ListId::product_materials(
                                &pid, &fid,
                            ),
                            &group_ids,
                            &mid,
                        );
                        clear_wall_selection(ui, &mut st.mat_selected, &mut st.mat_multi);
                        if seam_menu_pick(Some(n), 900)
                            == Some(SeamMenuPick::Paste)
                        {
                            if let Some(clip) =
                                self.page_ref.clipboard.current().cloned()
                            {
                                self.clip_paste_materials_into(&clip, &pid);
                                self.pd_reload_detail(st);
                            }
                        }
                    }
                    Some(0) => want_open = true,
                    Some(99) => {
                        let _ = self.call_work(
                            "PATCH",
                            &format!("/v1/products/{pid}/materials/{mid}"),
                            Some(json!({ "folder_id": "" })),
                        );
                        self.pd_reload_detail(st);
                    }
                    Some(n) if n == 200 + SIX_COPY || n == 200 + SIX_CUT => {
                        // 详情渲染中栈顶是占位墙：登记走显式
                        // 入口（有效选择整批）。
                        let ids = if selection_contains(
                            &st.mat_selected,
                            &st.mat_multi,
                            &mid,
                        ) {
                            effective_selection(&st.mat_selected, &st.mat_multi)
                        } else {
                            vec![mid.clone()]
                        };
                        self.clip_register_materials(
                            &pid,
                            ids,
                            &s(m, "folder_id"),
                            n == 200 + SIX_CUT,
                        );
                    }
                    Some(n) if n == 200 + SIX_PASTE => {
                        if let Some(clip) =
                            self.page_ref.clipboard.current().cloned()
                        {
                            self.clip_paste_materials_into(&clip, &pid);
                            self.pd_reload_detail(st);
                        }
                    }
                    Some(n) if n == 200 + SIX_DELETE => {
                        want_delete = true;
                    }
                    Some(n) if (100..200).contains(&n) => {
                        if let Some(f) = folders.get(n - 100) {
                            let fid = s(f, "id");
                            match self.call_work(
                                "PATCH",
                                &format!("/v1/products/{pid}/materials/{mid}"),
                                Some(json!({ "folder_id": fid })),
                            ) {
                                Ok(_) => {
                                    self.pd_reload_detail(st);
                                    self.msg = "材料已归档到文件夹".into();
                                }
                                Err(e) => self.msg = format!("移动材料失败：{e}"),
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if want_open {
            self.pd_open_material(st, m);
        }
        if want_delete {
            // Menu/button = bar = Delete key: the armed
            // set is the effective selection (this card
            // alone when it stood outside it), the same
            // set deckbar_delete_targets names.
            if !selection_contains(&st.mat_selected, &st.mat_multi, &mid) {
                st.mat_selected = Some(mid.clone());
                st.mat_multi.clear();
            }
            st.confirm_delete_material =
                effective_selection(&st.mat_selected, &st.mat_multi);
        }
        if editable
            && st.confirm_delete_material.first().map(String::as_str)
                == Some(mid.as_str())
        {
            let title = if st.confirm_delete_material.len() > 1 {
                format!(
                    "{} {} {}？",
                    tr("删除选中的"),
                    st.confirm_delete_material.len(),
                    tr("个材料")
                )
            } else {
                format!("{}「{}」？", tr("删除材料"), title)
            };
            match crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("product-material-delete"),
                crate::modal_kit::ConfirmSpec::danger(
                    &title,
                    tr("只移除材料引用，不删除被引用的内容。"),
                    tr("删除"),
                ),
            ) {
                crate::modal_kit::ConfirmOutcome::Confirmed => {
                    let armed = std::mem::take(&mut st.confirm_delete_material);
                    let mut failures: Vec<String> = Vec::new();
                    for m_id in &armed {
                        if let Err(e) = self.call_work(
                            "POST",
                            &format!(
                                "/v1/products/{pid}/materials/{m_id}/delete"
                            ),
                            Some(json!({})),
                        ) {
                            failures.push(e);
                        }
                    }
                    selection_remove(
                        &mut st.mat_selected,
                        &mut st.mat_multi,
                        &armed,
                    );
                    if failures.is_empty() {
                        self.pd_reload_detail(st);
                    } else {
                        self.msg = format!(
                            "删除材料失败：{}",
                            failures.join("；")
                        );
                        self.pd_reload_detail(st);
                    }
                }
                crate::modal_kit::ConfirmOutcome::Cancelled => {
                    st.confirm_delete_material.clear();
                }
                _ => {}
            }
        }
    }

    fn pd_add_material(&mut self, st: &mut ProductDetailState, body: Value) {
        self.pd_add_material_inner(st, body, false);
    }

    /// One material add; `quiet` suppresses the
    /// per-add message / modal close / reload so a
    /// batch (the photo album's multi-pick, line C)
    /// reports and reloads once. Returns whether the
    /// row landed.
    fn pd_add_material_inner(
        &mut self,
        st: &mut ProductDetailState,
        mut body: Value,
        quiet: bool,
    ) -> bool {
        let pid = st.product_id.clone();
        // File materials travel by blob (product
        // snapshot line): the picked file's bytes land
        // in the blob store that holds this product —
        // the local library for a local product, the
        // server for a server-held one — and the row
        // carries the blob form, never a path on this
        // machine. Link and intro materials ride
        // verbatim, as do canonical PPT references.
        let kind = s(&body, "kind");
        if qimu_core::store_misc::product_material_is_file_kind(&kind) {
            let path = s(&body, "path");
            if qimu_core::store_misc::product_material_blob_ref(&path)
                .is_none()
            {
                let bytes = match std::fs::read(&path) {
                    Ok(b) if !b.is_empty() => b,
                    Ok(_) => {
                        if !quiet {
                            self.msg = "所选文件为空".into();
                        }
                        return false;
                    }
                    Err(e) => {
                        if !quiet {
                            self.msg = format!("读取材料文件失败：{e}");
                        }
                        return false;
                    }
                };
                let file_name = std::path::Path::new(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "material.bin".to_string());
                let blob_path = if st.detail["local"] == true {
                    match self.local.as_ref() {
                        Some(local) => match local.file_put(&bytes) {
                            Ok(hash) => {
                                qimu_core::store_misc::product_material_blob_path(
                                    &hash, &file_name,
                                )
                            }
                            Err(e) => {
                                if !quiet {
                                    self.msg =
                                        format!("保存材料文件失败：{e}");
                                }
                                return false;
                            }
                        },
                        None => {
                            if !quiet {
                                self.msg = "本地库未打开，无法保存材料文件".into();
                            }
                            return false;
                        }
                    }
                } else {
                    // P4 sync-registered: the add seat's
                    // own upload leg, verdict in hand
                    // before the row is written — a
                    // failed upload writes no path-only
                    // row.
                    match self.call(
                        "POST",
                        &format!("/v1/products/{pid}/materials/file"),
                        Some(json!({
                            "file_name": file_name,
                            "data_base64": b64e(&bytes),
                        })),
                    ) {
                        Ok(v) => s(&v, "path"),
                        Err(e) => {
                            if !quiet {
                                self.msg = format!("上传材料文件失败：{e}");
                            }
                            return false;
                        }
                    }
                };
                if blob_path.is_empty() {
                    if !quiet {
                        self.msg = "保存材料文件失败".into();
                    }
                    return false;
                }
                body["path"] = json!(blob_path);
            }
        }
        match self.call_work("POST", &format!("/v1/products/{pid}/materials"), Some(body)) {
            Ok(_) => {
                if !quiet {
                    self.msg = "材料已添加".into();
                    st.add_mat_open = false;
                    self.pd_reload_detail(st);
                }
                true
            }
            Err(e) => {
                if !quiet {
                    self.msg = format!("添加材料失败：{e}");
                }
                false
            }
        }
    }

    /// Add photo materials (line C, product photo
    /// album): one multi-pick lands one material row
    /// per photo, in pick order, each validated as a
    /// decodable image before anything is stored (the
    /// cover pick's discipline) and carried by blob
    /// like every file material. The product's single
    /// 16:9 cover is untouched. Rows then live on the
    /// material wall as standard cards — selection,
    /// drag reorder, seam, copy / cut / paste and
    /// delete are the shared material seats, nothing
    /// photo-specific is re-invented.
    fn pd_add_photos(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState) {
        ui.label(
            egui::RichText::new(tr("可一次选择多张照片，每张成为一个照片材料，在材料墙上排序、查看。"))
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(8.0);
        if q_primary_button(ui, tr("选择照片…（可多选）")).clicked() {
            let Some(paths) = rfd::FileDialog::new()
                .add_filter(tr("图片"), &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
                .pick_files()
            else {
                return;
            };
            let mut added = 0usize;
            let mut skipped = 0usize;
            for path in &paths {
                let valid = std::fs::read(path).ok().and_then(|bytes| {
                    image::ImageReader::new(std::io::Cursor::new(&bytes))
                        .with_guessed_format()
                        .ok()
                        .and_then(|r| r.into_dimensions().ok())
                });
                match valid {
                    Some((w, h)) if (w as u64) * (h as u64) <= 100_000_000 => {}
                    _ => {
                        skipped += 1;
                        continue;
                    }
                }
                let title = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let body = json!({
                    "kind": "photo",
                    "path": path.display().to_string(),
                    "title": title,
                });
                if self.pd_add_material_inner(st, body, true) {
                    added += 1;
                } else {
                    skipped += 1;
                }
            }
            if added > 0 {
                st.add_mat_open = false;
                self.pd_reload_detail(st);
            }
            self.msg = if skipped > 0 {
                format!("已添加 {added} 张照片，{skipped} 张未能添加")
            } else {
                format!("已添加 {added} 张照片")
            };
        }
    }

    fn pd_add_ppt(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState) {
        if st.detail["local"] == true {
            // Snapshot form (verify 5619ac56): the same
            // published list the reference form below
            // offers — read for this detail session, never
            // the wall's cached rows — landed as its own
            // module version, so later publishes of the
            // source index do not move it. Page entities
            // stay shared with the originals (the canonical
            // model), and the label says so instead of
            // promising a freeze the model does not make.
            let published = self.pd_published_showroom(st).to_vec();
            let mut pick: Option<(String, String)> = None;
            ui.collapsing(tr("已发布的本地演示 · 添加当前放映快照"), |ui| {
                ui.label(tr(
                    "保留本次放映的页面与讲稿，不随原索引后续发布改变；页面与原页共享，之后改原页会同步到这份副本。",
                ));
                if published.is_empty() {
                    ui.label(
                        egui::RichText::new(tr("暂无已发布演示"))
                            .size(11.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
                for item in &published {
                    let title = s(item, "title");
                    if ui.button(format!("＋ {title}")).clicked() {
                        pick = Some((s(item, "id"), title));
                    }
                }
            });
            if let Some((id, title)) = pick {
                let version = (|| -> Result<String, String> {
                    let local = self.local.as_ref().ok_or("本地库未打开")?;
                    // Re-judge at click time: a demo taken
                    // down since the list was read must not
                    // be snapshotted into a product — the
                    // assembly seat itself does not check
                    // the published state. The landed
                    // language is the presentation's own,
                    // never a hardcoded default.
                    let language = {
                        let store = local
                            .store
                            .lock()
                            .map_err(|_| "本地库暂不可用".to_string())?;
                        store.validate_showroom_material_ref(&id)?;
                        let item = store
                            .get_showroom(&id)?
                            .ok_or("本地演示不存在")?;
                        let index_id = item
                            .canon_index_id
                            .as_deref()
                            .ok_or("该演示不是新版索引发布")?;
                        store
                            .read_showroom_canon_entries(
                                index_id,
                                item.canon_commit_id.as_deref(),
                                None,
                            )?
                            .first()
                            .map(|e| e.language.clone())
                            .filter(|l| !l.is_empty())
                    };
                    let (bytes, _) = local
                        .assemble_showroom_deck(&id, true)
                        .ok_or("本地演示不存在")??;
                    // Through the LocalStore seat, so the
                    // snapshot module lands in the library's
                    // default group like every other paste
                    // landing — not ungrouped on the wall.
                    let landing = local.land_paste_fragment(
                        &title,
                        &bytes,
                        language.as_deref(),
                    )?;
                    Ok(landing.version_id)
                })();
                match version {
                    Ok(v) => {
                        let added = self.pd_add_material_inner(
                            st,
                            json!({
                                "kind": "ppt",
                                "title": title,
                                "ref_kind": "module_version",
                                "ref_id": v,
                            }),
                            false,
                        );
                        if !added {
                            self.msg = format!(
                                "快照已生成为模块「{title}」，但材料未能添加，可在模块墙找到它"
                            );
                        }
                    }
                    Err(e) => {
                        self.msg = format!("无法添加演示快照：{e}")
                    }
                }
            }
        }
        // Line R7a (D5): the legacy deck / index creation
        // segments are retired — a new ppt material can only
        // be created in the canonical module_index /
        // module_version forms below. Stock legacy rows keep
        // reading through the standing read paths until line
        // R7b removes those arms.
        // Line C-demo: published demos first — adding
        // one references it (nothing is copied), its
        // updates are followed, and only `live` demos
        // list (pd_published_showroom filters both
        // holders).
        ui.label(
            mini_title_text(tr("已发布演示（点一行添加，引用跟随更新）")),
        );
        ui.add_space(4.0);
        let published = self.pd_published_showroom(st).to_vec();
        if published.is_empty() {
            ui.label(
                egui::RichText::new(tr("暂无已发布演示"))
                    .size(11.5)
                    .color(palette_color(TEXT_WEAK)),
            );
        }
        for it in &published {
            let name = s(it, "title");
            if ui
                .add(egui::Button::new(
                    egui::RichText::new(format!("＋ {name}")).size(12.0),
                ))
                .clicked()
            {
                self.pd_add_material(
                    st,
                    json!({
                        "kind": "ppt",
                        "ref_kind": "showroom",
                        "ref_id": s(it, "id"),
                        "title": name,
                    }),
                );
            }
        }
        ui.add_space(10.0);
        ui.label(
            mini_title_text(tr("索引（按索引发布策略更新）")),
        );
        ui.add_space(4.0);
        let canon_indexes = self.pd_canonical_indexes(st).to_vec();
        if canon_indexes.is_empty() {
            ui.label(
                egui::RichText::new(tr("暂无可选新索引"))
                    .size(11.5)
                    .color(palette_color(TEXT_WEAK)),
            );
        }
        for ix in &canon_indexes {
            let name = s(ix, "name");
            if ui
                .add(egui::Button::new(
                    egui::RichText::new(format!("＋ {name}")).size(12.0),
                ))
                .clicked()
            {
                self.pd_add_material(
                    st,
                    json!({
                        "kind": "ppt",
                        "ref_kind": "module_index",
                        "ref_id": s(ix, "id"),
                        "title": name,
                    }),
                );
            }
        }
        ui.add_space(10.0);
        ui.label(
            mini_title_text(tr("模块版本（点一行添加其最新正式版）")),
        );
        ui.add_space(4.0);
        let canon_modules = self.pd_canonical_modules(st).to_vec();
        if canon_modules.is_empty() {
            ui.label(
                egui::RichText::new(tr("暂无可选模块"))
                    .size(11.5)
                    .color(palette_color(TEXT_WEAK)),
            );
        }
        for md in &canon_modules {
            let name = s(md, "name");
            if ui
                .add(egui::Button::new(
                    egui::RichText::new(format!("＋ {name}")).size(12.0),
                ))
                .clicked()
            {
                // The material pins the module's latest
                // active formal version at add time (the
                // fixed form); the module detail read at
                // click time is what names it.
                match self.call_work("GET", &format!("/v1/modules/{}", s(md, "id")), None) {
                    Ok(v) => {
                        let versions = v
                            .get("versions")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        match pd_latest_formal(&versions) {
                            Some((vid, number)) => {
                                self.pd_add_material(
                                    st,
                                    json!({
                                        "kind": "ppt",
                                        "ref_kind": "module_version",
                                        "ref_id": vid,
                                        "title": format!("{name} · {number}"),
                                    }),
                                );
                            }
                            None => self.msg = "该模块还没有正式版本".into(),
                        }
                    }
                    Err(e) => self.msg = format!("读取模块失败：{e}"),
                }
            }
        }
    }

    /// Add an intro material: title + body text the
    /// display face presents for presenting (user ruling
    /// 2026-12-13). Drafts ride the intro modal's fields.
    fn pd_add_intro(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState) {
        ui.add(
            egui::TextEdit::singleline(&mut st.intro_title_draft)
                .hint_text(tr("介绍标题（如：产品概述）"))
                .desired_width(ui.available_width()),
        );
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::multiline(&mut st.intro_body_draft)
                .hint_text(tr("产品介绍正文"))
                .desired_width(ui.available_width())
                .desired_rows(8),
        );
        ui.add_space(8.0);
        if q_primary_button(ui, tr("添加产品介绍")).clicked() {
            if st.intro_title_draft.trim().is_empty()
                && st.intro_body_draft.trim().is_empty()
            {
                self.msg = "请填写介绍标题或正文".into();
            } else {
                let body = json!({
                    "kind": "intro",
                    "title": st.intro_title_draft.trim(),
                    "body": st.intro_body_draft,
                });
                st.intro_title_draft.clear();
                st.intro_body_draft.clear();
                self.pd_add_material(st, body);
            }
        }
    }

    /// Add a file material (video / Word / Excel / 3D model): a
    /// local file path reference, opened with the system
    /// default program — no built-in viewer (user ruling
    /// 2026-12-13).
    fn pd_add_file(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState, kind: &str) {
        let (filter_name, exts, pick_label, add_label): (&str, &[&str], &str, &str) =
            match kind {
                "video" => (
                    tr("视频"),
                    &["mp4", "mov", "mkv", "avi", "webm", "wmv", "m4v"],
                    tr("选择视频文件…"),
                    tr("添加视频"),
                ),
                "word" => (
                    tr("Word 文档"),
                    &["doc", "docx", "rtf", "odt"],
                    tr("选择 Word 文件…"),
                    tr("添加 Word"),
                ),
                "excel" => (
                    tr("Excel 表格"),
                    &["xlsx", "xls"],
                    tr("选择 Excel 文件…"),
                    tr("添加 Excel"),
                ),
                _ => (
                    tr("3D 模型"),
                    &[
                        "glb", "gltf", "obj", "stl", "step", "stp", "fbx", "3mf", "ply",
                        "iges", "igs",
                    ],
                    tr("选择 3D 模型文件…"),
                    tr("添加 3D 模型"),
                ),
            };
        ui.horizontal(|ui| {
            if btn_default(ui, pick_label).clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(filter_name, exts)
                    .pick_file()
                {
                    st.file_path = path.display().to_string();
                    if st.file_title.trim().is_empty() {
                        st.file_title = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                    }
                }
            }
            if !st.file_path.is_empty() {
                ui.label(
                    egui::RichText::new(&st.file_path)
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            }
        });
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::singleline(&mut st.file_title)
                .hint_text(tr("材料标题"))
                .desired_width(ui.available_width()),
        );
        ui.add_space(8.0);
        if q_primary_button(ui, add_label).clicked() {
            if st.file_path.trim().is_empty() {
                self.msg = "请先选择文件".into();
            } else {
                let body = json!({
                    "kind": kind,
                    "path": st.file_path.trim(),
                    "title": st.file_title.trim(),
                });
                st.file_path.clear();
                st.file_title.clear();
                self.pd_add_material(st, body);
            }
        }
    }

    fn pd_add_pdf(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState) {
        ui.horizontal(|ui| {
            if btn_default(ui, tr("选择 PDF 文件…")).clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .pick_file()
                {
                    st.pdf_path = path.display().to_string();
                    if st.pdf_title.trim().is_empty() {
                        st.pdf_title = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                    }
                }
            }
            if !st.pdf_path.is_empty() {
                ui.label(
                    egui::RichText::new(&st.pdf_path)
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            }
        });
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::singleline(&mut st.pdf_title)
                .hint_text(tr("文档标题"))
                .desired_width(ui.available_width()),
        );
        ui.add_space(8.0);
        if q_primary_button(ui, tr("添加文档")).clicked() {
            if st.pdf_path.trim().is_empty() {
                self.msg = "请先选择 PDF 文件".into();
            } else {
                let body = json!({
                    "kind": "pdf",
                    "path": st.pdf_path.trim(),
                    "title": st.pdf_title.trim(),
                });
                st.pdf_path.clear();
                st.pdf_title.clear();
                self.pd_add_material(st, body);
            }
        }
    }

    fn pd_add_link(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState) {
        ui.add(
            egui::TextEdit::singleline(&mut st.link_url)
                .hint_text(tr("链接地址（https://…）"))
                .desired_width(ui.available_width()),
        );
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::singleline(&mut st.link_title)
                .hint_text(tr("链接标题"))
                .desired_width(ui.available_width()),
        );
        ui.add_space(8.0);
        if q_primary_button(ui, tr("添加链接")).clicked() {
            if st.link_url.trim().is_empty() {
                self.msg = "请先填写链接地址".into();
            } else {
                let body = json!({
                    "kind": "link",
                    "url": st.link_url.trim(),
                    "title": st.link_title.trim(),
                });
                st.link_url.clear();
                st.link_title.clear();
                self.pd_add_material(st, body);
            }
        }
    }
}


/// Product page state (product module phase 1, 2026-11-30):
/// the wall's folder selection and search, the product list
/// cache the wall renders, and the drill stack. The wall does
/// not split by origin (user ruling 2026-11-30): local and
/// server-dispatched products share one wall; a dispatched
/// card carries a cloud tag, and its row says whether this
/// library holds a cached copy (`_local`) or only the server
/// reference (`_remote`) — both stamps are client-side only,
/// set by reread_products.
/// Products are working data served through call_work (the
/// local library first, REST for products this library does
/// not hold — shared or dispatched ones).
pub(super) struct ProductsState {
    /// Folder selection: None = every folder; Some(id) = that
    /// folder; Some("") = 未分组 (folder_id null). Under the
    /// dual-state tree (user ruling 2026-12-04) this is the
    /// plain selection only — the create target and the
    /// delete focus; it no longer filters the wall.
    pub(super) folder_sel: Option<String>,
    /// The folder tree's filter anchor (dual-state tree,
    /// user ruling 2026-12-04): set by a double-click on a
    /// folder row (product folders are flat, so the anchor's
    /// subtree is the folder itself; Some("") anchors on
    /// 未分组）, cleared by any plain click. While it is
    /// Some, the wall and the item filter narrow to it.
    pub(super) folder_filter: Option<String>,
    /// One-shot scroll intent for the wall (a plain folder
    /// click, registered by the unified landing): the
    /// shared slot shape — Some(None) = the wall's top,
    /// Some(Some(id)) = that folder's group, "" inside for
    /// the 未分组 group. Taken by pd_wall on its next
    /// render.
    pub(super) folder_scroll: Option<Option<String>>,
    pub(super) search: String,
    /// The product list cache (list payload rows, each with
    /// material_count). Fed by reread_products.
    pub(super) items: Vec<Value>,
    pub(super) folders: Vec<Value>,
    /// Set whenever the list may have changed; the wall takes
    /// it on entry and after every mutation.
    pub(super) stale: bool,
    /// Async P1-B: the standing reread's slot (the list leg
    /// chains into the dispatched leg before the wall's rows
    /// are replaced).
    pub(super) list_state: CallState<()>,
    /// Async P1-B: the list leg's rows, held while the
    /// dispatched leg is in flight — the merge that used to
    /// run inline in `reread_products` runs in the fill-in
    /// over exactly these rows.
    pub(super) list_partial: Option<Vec<Value>>,
    pub(super) selected: Option<String>,
    /// Ctrl/⌘ multi-selection under the shared selection model.
    pub(super) multi: Vec<String>,
    /// Card rects of the current wall render (blank-click hit
    /// test), rebuilt by every wall render.
    pub(super) frame_rects: Vec<egui::Rect>,
    /// Each card's frame rect from the previous render
    /// (line XF), keyed by product id: the standard
    /// card's gesture signals are read over the WHOLE
    /// card, and that read must be allocated before the
    /// card's own cache-row actions exist — the fork's
    /// hit test hands a click to the last widget created
    /// over the point (hit_test's tie rule), so a
    /// whole-card interact allocated after the card
    /// would sit on top of the cache row's seats and
    /// take their clicks. The previous frame's rect is
    /// the seat — the same previous-pass basis egui's
    /// own hit test reads — refreshed from the card's
    /// frame response after every render and pruned
    /// against the live list on every wall render.
    pub(super) card_rects: std::collections::HashMap<String, egui::Rect>,
    pub(super) create_open: bool,
    pub(super) create_name: String,
    pub(super) create_intro: String,
    /// The cover image picked in the create form
    /// (cover_ref `img:<hash>`, user ruling 2026-12-13),
    /// written with the product on create.
    /// Picked cover for the create form: the `img:<hash>`
    /// reference plus its bytes. The bytes ride along
    /// because the picked blob is unreferenced until the
    /// product row lands — under the 30-second byte
    /// grace it may be reclaimed while the form stands
    /// open, so create re-puts them first.
    pub(super) create_cover: Option<(String, Vec<u8>)>,
    /// A wall delete standing at its standard confirmation
    /// (line XT-6, gap G10): the bottom bar's product_wall
    /// targets arm this — (product id, display name) pairs
    /// in selection order — and the wall renders the US
    /// standard confirm; only the confirmed answer runs
    /// the deletes (the detail face's route). The bar
    /// itself never deletes a product.
    pub(super) wall_delete_confirm: Option<Vec<(String, String)>>,
    /// The wall card drag's shared seat (line B): seated
    /// by pd_product_card's long press, run by pd_wall's
    /// housekeeping, resolved against the seam geometry
    /// after the sections render.
    pub(super) drag_press: Option<CardDragSeat>,
    pub(super) stack: NavStack<ProductsFrame>,
}

impl Default for ProductsState {
    fn default() -> Self {
        Self {
            folder_sel: None,
            folder_filter: None,
            folder_scroll: None,
            search: String::new(),
            items: Vec::new(),
            folders: Vec::new(),
            stale: true,
            list_state: CallState::Idle,
            list_partial: None,
            selected: None,
            multi: Vec::new(),
            frame_rects: Vec::new(),
            card_rects: std::collections::HashMap::new(),
            create_open: false,
            create_name: String::new(),
            create_intro: String::new(),
            create_cover: None,
            wall_delete_confirm: None,
            drag_press: None,
            stack: NavStack::new(ProductsFrame::Wall),
        }
    }
}

/// One frame of the product drill stack: the wall, or one
/// product's detail (materials aggregate).
pub(super) enum ProductsFrame {
    Wall,
    Detail(ProductDetailState),
}

/// The open product's detail frame state: the detail payload
/// ({product, materials, local?}) plus the add-material form
/// drafts. The frame owns its drafts (drill-down discipline).
pub(super) struct ProductDetailState {
    pub(super) product_id: String,
    pub(super) detail: Value,
    /// Async P1-B: the open read is in flight; the frame
    /// renders its empty-detail body until the fill-in
    /// lands the payload (or retires the frame).
    pub(super) open_in_flight: bool,
    /// Header edit drafts (name / intro), seeded from the
    /// payload at open time.
    pub(super) name_draft: String,
    pub(super) intro_draft: String,
    /// Add-material tab: 0 = 演示/索引, 1 = PDF 文档, 2 = 链接.
    pub(super) mat_tab: usize,
    pub(super) pdf_title: String,
    pub(super) pdf_path: String,
    pub(super) link_title: String,
    pub(super) link_url: String,
    /// Material ids armed for the two-step inline delete
    /// (the effective selection the resolver named).
    pub(super) confirm_delete_material: Vec<String>,
    pub(super) confirm_delete_product: bool,
    /// Info edit mode (detail redesign 2026-12-13): the
    /// header info stands as display text until 编辑
    /// opens the form seats.
    pub(super) info_editing: bool,
    /// The add-material standard modal's open state.
    pub(super) add_mat_open: bool,
    /// The material card wall's selection: the shared
    /// model's (anchor, multi) pair over material ids
    /// (double click opens).
    pub(super) mat_selected: Option<String>,
    pub(super) mat_multi: Vec<String>,
    /// Material card rects from the previous render
    /// (whole-card gesture read, the product wall's
    /// card_rects discipline).
    pub(super) mat_rects: std::collections::HashMap<String, egui::Rect>,
    /// Display vs edit face (user ruling 2026-12-13):
    /// double-click opens the clean display face for
    /// presenting; the wall card's right-click 编辑产品
    /// opens the edit face with every edit seat.
    pub(super) detail_edit: bool,
    /// The intro material open in its reading modal
    /// (material id), with edit drafts for the edit face.
    pub(super) intro_open: Option<String>,
    /// The photo material open in the album viewer
    /// (material id, line C); prev / next walk the
    /// product's photo materials in wall order.
    pub(super) photo_open: Option<String>,
    pub(super) intro_title_draft: String,
    pub(super) intro_body_draft: String,
    /// File-material add drafts (video / word / excel / model3d
    /// share the pdf form's shape).
    pub(super) file_path: String,
    pub(super) file_title: String,
    /// Material file tree (2026-12-13): filter anchor
    /// (None = all, Some("") = unfiled, Some(id) = that
    /// folder's subtree), one-shot scroll intent,
    /// collapsed folder ids, the folder-name modal
    /// (mode, target id), and the material being dragged
    /// onto a folder row.
    pub(super) mat_folder_filter: Option<String>,
    pub(super) mat_folder_scroll: Option<Option<String>>,
    pub(super) mat_folder_collapsed: std::collections::HashSet<String>,
    pub(super) folder_name_open: Option<(String, String)>,
    pub(super) folder_name_draft: String,
    /// The material drag's shared seat (line B): seated
    /// by the card's long press, resolved by the tree
    /// rows (filing) and the card wall (reorder) -- one
    /// gesture, the drop reads where the pointer stands.
    pub(super) mat_press: Option<CardDragSeat>,
    /// Canonical material sources (line SR2-a): the
    /// canonical index / module lists the add-material
    /// panel offers beside the legacy deck / index lists,
    /// read once per detail session (None = not read yet);
    /// a detail reload voids them with the rest of the
    /// session state.
    pub(super) canonical_indexes: Option<Vec<Value>>,
    pub(super) canonical_modules: Option<Vec<Value>>,
    /// Published demos the add-material selector offers
    /// (line C-demo): live + canon-anchored only, read
    /// once per detail session from the product's holder
    /// (local library / organization server).
    pub(super) published_showroom: Option<Vec<Value>>,
    /// Canonical materials' standing presentation facts
    /// (line SR2-b): material id -> the presentation read
    /// (cover version / landed language / page count /
    /// the cover version's review mark), tagged with the
    /// standing language they were read at; a preference
    /// move re-reads them (the map is keyed by the
    /// language, not just filled once). None = not read
    /// yet; a material absent from the map read as
    /// non-canonical or unreachable and presents without
    /// the borrowed facts.
    pub(super) canon_present:
        Option<(String, std::collections::HashMap<String, Value>)>,
    /// The presentable languages the canonical materials
    /// contributed at probe time (line SR2-b) — since
    /// line R7b they ARE the face's available languages
    /// (the legacy harvest is retired).
    pub(super) lang_canon_langs: Vec<String>,
    /// Language switch (product face of the 三面统一
    /// caliber, user rulings 2026-12-04 01:09 + 22:58):
    /// the switched view's target language while one
    /// stands; None = the standing presentation. A
    /// product holds no language entity of its own —
    /// the switch re-presents its referenced materials
    /// (each by its own face's resolution), never the
    /// product itself.
    pub(super) view_lang: Option<String>,
    /// The presentation language standing when the
    /// current switch was applied — the menu's way
    /// back. Clearing restores the standing
    /// presentation, which follows the global
    /// preference; a switch-to-switch keeps the
    /// original standing language.
    pub(super) lang_stand: String,
    /// Per-material switch inputs, built by the probe
    /// from the detail payload, aligned with the
    /// detail's materials order. None while unprobed.
    pub(super) lang_src: Option<Vec<PdMatSrc>>,
    /// Languages the probe found presentable;
    /// None while the probe has not run.
    pub(super) lang_avail: Option<Vec<String>>,
    /// Per-material switched presentation, aligned
    /// with the materials order; Some only while a
    /// switched view stands complete.
    pub(super) lang_present: Option<Vec<PdMatPresent>>,
    /// Apply bookkeeping: per-material result slots
    /// aligned with lang_src, plus the count of
    /// resolve calls still outstanding (always zero
    /// since the canonical apply went synchronous,
    /// line R7b; kept for the clear/reload discipline).
    pub(super) lang_results: Vec<Option<PdMatPresent>>,
    pub(super) lang_pending: usize,
    /// Bumped on every apply / clear / reload; a
    /// landing whose captured sequence no longer
    /// matches is void (the deck face's apply
    /// discipline).
    pub(super) lang_apply_seq: u64,
    /// The probe runs once per detail load; a reload
    /// re-arms it (a switch never survives a reload,
    /// the index face's discipline).
    pub(super) lang_probe_started: bool,
    /// 客户展示模式 (products_customer.rs): presentation
    /// face over this frame, standing material index,
    /// and a language switch parked until the frame is
    /// back on the stack top (the switch reads it).
    pub(super) customer_mode: bool,
    pub(super) customer_idx: usize,
    pub(super) customer_lang_pending: Option<Option<String>>,
}

/// One product material's language-switch inputs: the
/// cover version the standing row presents (the
/// landing pad for materials with no resolvable
/// entries) and, for a canonical material, its target.
/// Legacy deck / index materials carried lang-resolve
/// items and a published flag here until line R7b
/// retired them; they now ride the neutral leg (no
/// canon, no cover) and present verbatim in every
/// language.
#[derive(Clone)]
pub(super) struct PdMatSrc {
    pub(super) mat_id: String,
    pub(super) stand_cover: String,
    /// The canonical target of a canonical material
    /// (line SR2-b): (ref_kind, ref_id) for module_index
    /// / module_version materials, whose switch resolves
    /// through the unified chain's presentation read
    /// instead of the lang-resolve items; None for every
    /// other kind.
    pub(super) canon: Option<(String, String)>,
}

/// One material's switched presentation: the cover
/// version the row now presents (its review mark
/// follows this version, the standing rule) and the
/// material-level roll-up of its entries' switch
/// dispositions, in the index face's mark vocabulary.
/// `review` is a canonical material's borrowed mark —
/// the source wording standing on its presented cover
/// version, read with the presentation itself (a
/// canonical version's mark has no legacy payload to
/// ride); other kinds leave it None.
#[derive(Clone)]
pub(super) struct PdMatPresent {
    pub(super) fallback_languages: Vec<String>,
    pub(super) cover_vid: String,
    pub(super) mark: Option<crate::index::LangSwitchMark>,
    pub(super) review: Option<String>,
}

/// Async P3: the product-cache chain's continuation — the
/// product id/name the sync seat held on its stack, and
/// which leg the flight was.
pub(super) struct PdCacheCtx {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) stage: PdCacheStage,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum PdCacheStage {
    Detail,
    Cache,
}

impl App {
    /// The product-cache chain's landing (async P3): leg 1
    /// builds the cache body from the detail payload and
    /// submits leg 2; leg 2 lands the sync seat's outcome
    /// lines verbatim.
    pub(super) fn on_product_cache_landed(
        &mut self,
        ev: RemoteEvent,
        ctx: Option<PdCacheCtx>,
    ) {
        let Some(ctx) = ctx else { return };
        match ctx.stage {
            PdCacheStage::Detail => match ev.outcome {
                Ok(detail) => {
                    // The cache landing carries every
                    // material kind (product snapshot
                    // line): file materials' blobs are
                    // pulled beside their rows and the
                    // material tree rides along, so the
                    // cached copy opens offline whole.
                    // P4 sync-registered: the cache
                    // click's own pulls, before the
                    // landing leg is submitted.
                    let mut blobs = serde_json::Map::new();
                    let mut material_decks = serde_json::Map::new();
                    let mut pull_err = String::new();
                    if let Some(mats) =
                        detail["materials"].as_array()
                    {
                        for m in mats {
                            let kind = s(m, "kind");
                            // Each PPT material's own deck
                            // (cross-library snapshot line):
                            // its reference names the server
                            // library's ids, so the cache
                            // landing rebuilds it locally
                            // from this deck. Verify
                            // 5619ac56, corrected: a canonical
                            // material whose deck cannot be
                            // fetched as a real, non-empty
                            // presentation stops the update
                            // BEFORE the standing copy is
                            // replaced — non-empty base64
                            // alone proved nothing, and the
                            // landing rebuild swallows a bad
                            // deck only after the replace. A
                            // legacy-form row keeps the A4
                            // posture: it caches without a
                            // deck and stands in the
                            // integrity check instead of
                            // blocking the whole product.
                            if kind == "ppt" {
                                let canonical = matches!(
                                    s(m, "ref_kind").as_str(),
                                    "module_index"
                                        | "module_version"
                                        | "showroom"
                                );
                                if canonical {
                                    let mid = s(m, "id");
                                    let fetched = self.call(
                                        "POST",
                                        &format!(
                                            "/v1/products/{}/materials/{mid}/export",
                                            ctx.id
                                        ),
                                        Some(json!({})),
                                    );
                                    let valid = fetched.as_ref().ok().and_then(|v| {
                                        let data = s(v, "data_base64");
                                        let bytes = b64d(&data).ok()?;
                                        let package =
                                            qimu_core::pptx::Package::load(&bytes)
                                                .ok()?;
                                        let slides =
                                            qimu_core::pptx::slides(&package)
                                                .ok()?;
                                        (!slides.is_empty()).then_some(data)
                                    });
                                    match valid {
                                        Some(data) => {
                                            material_decks
                                                .insert(mid, json!(data));
                                        }
                                        None => {
                                            self.msg = format!(
                                                "无法下载演示「{}」，已停止更新并保留原副本",
                                                s(m, "title")
                                            );
                                            return;
                                        }
                                    }
                                }
                                continue;
                            }
                            if !qimu_core::store_misc::product_material_is_file_kind(&kind) {
                                continue;
                            }
                            let Some((hash, _)) =
                                qimu_core::store_misc::product_material_blob_ref(&s(m, "path"))
                            else {
                                continue;
                            };
                            if blobs.contains_key(&hash) {
                                continue;
                            }
                            if let Some(local) = self.local.as_ref() {
                                if let Ok(bytes) = local.file_get(&hash) {
                                    blobs.insert(
                                        hash,
                                        json!(b64e(&bytes)),
                                    );
                                    continue;
                                }
                            }
                            match self.call(
                                "GET",
                                &format!(
                                    "/v1/products/{}/materials/{}/file",
                                    ctx.id,
                                    s(m, "id")
                                ),
                                None,
                            ) {
                                Ok(v) => {
                                    if let Some(data) = v
                                        .get("data_base64")
                                        .and_then(|x| x.as_str())
                                    {
                                        blobs.insert(
                                            hash,
                                            json!(data),
                                        );
                                    }
                                }
                                Err(e) => pull_err = e,
                            }
                        }
                    }
                    // The dispatched cover image rides the
                    // cache landing too (line T4): without
                    // its blob the cached copy's wall card
                    // would fall back to the glyph offline.
                    let cover_ref = s(&detail["product"], "cover_ref");
                    if let Some(hash) =
                        qimu_core::store_misc::product_cover_image_hash(
                            &cover_ref,
                        )
                    {
                        if !blobs.contains_key(hash) {
                            let local_bytes = self
                                .local
                                .as_ref()
                                .and_then(|l| l.file_get(hash).ok());
                            match local_bytes {
                                Some(bytes) => {
                                    blobs.insert(
                                        hash.to_string(),
                                        json!(b64e(&bytes)),
                                    );
                                }
                                None => match self.call(
                                    "GET",
                                    &format!("/v1/products/{}/cover", ctx.id),
                                    None,
                                ) {
                                    Ok(v) => {
                                        match v
                                            .get("data_base64")
                                            .and_then(|x| x.as_str())
                                            .filter(|d| !d.is_empty())
                                        {
                                            Some(data) => {
                                                blobs.insert(
                                                    hash.to_string(),
                                                    json!(data),
                                                );
                                            }
                                            None => {
                                                pull_err =
                                                    "服务器未返回产品图片"
                                                        .into()
                                            }
                                        }
                                    }
                                    Err(e) => pull_err = e,
                                },
                            }
                        }
                    }
                    if let Some(mats) = detail["materials"].as_array() {
                        for m in mats {
                            if !qimu_core::store_misc::product_material_is_file_kind(
                                &s(m, "kind"),
                            ) {
                                continue;
                            }
                            let Some((hash, _)) =
                                qimu_core::store_misc::product_material_blob_ref(
                                    &s(m, "path"),
                                )
                            else {
                                continue;
                            };
                            let present = blobs
                                .get(&hash)
                                .and_then(Value::as_str)
                                .is_some_and(|data| {
                                    b64d(data)
                                        .is_ok_and(|bytes| !bytes.is_empty())
                                });
                            if !present {
                                self.msg = format!(
                                    "材料「{}」未下载，已保留原副本",
                                    s(m, "title")
                                );
                                return;
                            }
                        }
                    }
                    if !pull_err.is_empty() {
                        self.msg = format!("缓存失败：{pull_err}");
                        return;
                    }
                    let body = json!({
                        "product": detail["product"].clone(),
                        "materials": detail["materials"].clone(),
                        "material_folders": detail["material_folders"].clone(),
                        "blobs": Value::Object(blobs),
                        "material_decks": Value::Object(material_decks),
                    });
                    match self.remote_submit_work(
                        RemoteKind::ProductCache,
                        &format!("pd-cache:{}", ctx.id),
                        "POST",
                        format!("/v1/products/{}/cache", ctx.id),
                        Some(body),
                        None,
                    ) {
                        SubmitResult::Flight(tok) => {
                            self.pd_cache_ctx.insert(
                                tok,
                                PdCacheCtx {
                                    stage: PdCacheStage::Cache,
                                    ..ctx
                                },
                            );
                        }
                        SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                            self.msg =
                                format!("缓存失败：{}", f.into_string());
                        }
                    }
                }
                Err(f) => {
                    self.msg = format!("缓存失败：{}", f.into_string());
                }
            },
            PdCacheStage::Cache => match ev.outcome {
                Ok(v) => {
                    self.products.stale = true;
                    let issues = v["material_issues"]
                        .as_array()
                        .map(|a| a.len())
                        .unwrap_or(0);
                    self.msg = if issues > 0 {
                        format!(
                            "已缓存到本地：{}，但有 {issues} 个材料在本机打不开（可在产品详情查看）",
                            ctx.name
                        )
                    } else {
                        format!("已下载「{}」，请在详情中检查离线演示材料", ctx.name)
                    };
                }
                Err(f) => {
                    self.msg = format!("缓存失败：{}", f.into_string());
                }
            },
        }
    }
}

#[cfg(test)]
mod pd_drag_wall_tests {
    use super::*;

    fn groups() -> Vec<(Option<String>, Vec<String>)> {
        vec![
            (None, vec!["a".into(), "b".into()]),
            (Some("f1".into()), vec!["c".into(), "d".into()]),
            (Some("f2".into()), Vec::new()),
        ]
    }

    fn state() -> PdDragWallState {
        let card = |x: f32, y: f32| {
            egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(100.0, 80.0))
        };
        PdDragWallState {
            dragged: vec!["a".into()],
            placeholder: PdDragPlaceholder::Shown(None, Some("b".into())),
            anchor: Some(egui::pos2(50.0, 50.0)),
            cards: vec![
                ("b".into(), None, card(120.0, 20.0)),
                ("c".into(), Some("f1".into()), card(0.0, 140.0)),
                ("d".into(), Some("f1".into()), card(120.0, 140.0)),
            ],
            blocks: vec![
                (
                    None,
                    egui::Rect::from_min_max(
                        egui::pos2(0.0, 0.0),
                        egui::pos2(220.0, 120.0),
                    ),
                ),
                (
                    Some("f1".into()),
                    egui::Rect::from_min_max(
                        egui::pos2(0.0, 120.0),
                        egui::pos2(220.0, 240.0),
                    ),
                ),
                (
                    Some("f2".into()),
                    egui::Rect::from_min_max(
                        egui::pos2(0.0, 240.0),
                        egui::pos2(220.0, 280.0),
                    ),
                ),
            ],
            placeholders: vec![card(0.0, 20.0)],
        }
    }

    #[test]
    fn candidate_crosses_groups_and_lands_empty_group() {
        let clip = egui::Rect::from_min_max(
            egui::pos2(0.0, 0.0),
            egui::pos2(400.0, 400.0),
        );
        let allowed = |_: &Option<String>| true;
        // Right half of c seats in front of d, in f1.
        assert_eq!(
            pd_drag_candidate(
                &state(),
                &groups(),
                &["a".into()],
                &allowed,
                egui::pos2(90.0, 180.0),
                clip,
            ),
            Some((Some("f1".into()), Some("d".into())))
        );
        // The empty f2 block appends.
        assert_eq!(
            pd_drag_candidate(
                &state(),
                &groups(),
                &["a".into()],
                &allowed,
                egui::pos2(50.0, 260.0),
                clip,
            ),
            Some((Some("f2".into()), None))
        );
        // The placeholder keep zone holds the shown seat.
        assert_eq!(
            pd_drag_candidate(
                &state(),
                &groups(),
                &["a".into()],
                &allowed,
                egui::pos2(50.0, 60.0),
                clip,
            ),
            Some((None, Some("b".into())))
        );
        // Left of the wall (the tree) is no landing.
        assert_eq!(
            pd_drag_candidate(
                &state(),
                &groups(),
                &["a".into()],
                &allowed,
                egui::pos2(-60.0, 180.0),
                clip,
            ),
            None
        );
    }

    #[test]
    fn candidate_refuses_a_folder_the_batch_may_not_write() {
        let clip = egui::Rect::from_min_max(
            egui::pos2(0.0, 0.0),
            egui::pos2(400.0, 400.0),
        );
        // A read-only batch standing in the unfiled group
        // lands nowhere else.
        let allowed = |folder: &Option<String>| folder.is_none();
        assert_eq!(
            pd_drag_candidate(
                &state(),
                &groups(),
                &["a".into()],
                &allowed,
                egui::pos2(90.0, 180.0),
                clip,
            ),
            None
        );
    }

    #[test]
    fn seat_crosses_groups_past_the_dead_zone() {
        let shown = PdDragPlaceholder::Shown(None, Some("b".into()));
        let anchor = Some(egui::pos2(50.0, 50.0));
        let (next, _) = pd_drag_next_placeholder(
            &shown,
            anchor,
            Some((Some("f1".into()), Some("d".into()))),
            egui::pos2(54.0, 50.0),
        );
        assert_eq!(next, shown);
        let (next, _) = pd_drag_next_placeholder(
            &shown,
            anchor,
            Some((Some("f1".into()), Some("d".into()))),
            egui::pos2(70.0, 50.0),
        );
        assert_eq!(
            next,
            PdDragPlaceholder::Shown(Some("f1".into()), Some("d".into()))
        );
    }

    #[test]
    fn normalize_before_reads_behind_the_batch() {
        let group: Vec<String> =
            vec!["a".into(), "b".into(), "c".into(), "d".into()];
        assert_eq!(
            pd_drag_normalize_before(
                &group,
                &["b".into(), "c".into()],
                Some("b".into()),
            ),
            Some("d".into())
        );
        assert_eq!(
            pd_drag_normalize_before(&group, &["a".into()], Some("x".into())),
            None
        );
    }
}
