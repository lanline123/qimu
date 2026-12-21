//! 全部墙×组织墙的共享纯函数层（收敛第 6 批）。
//!
//! 两面墙的状态、缓存、座位表与过滤/搜索槽故意分离
//! （见 all.rs / allwall.rs 文件头：合并集来源与口径
//! 不同，互不借读），本文件只收两边逐字相同的机器：
//! 来源指纹、缓存读法、过滤+搜索、盖戳去重、最新优先
//! 排序、手动座位重排、墙面渲染壳、卡片顺序矩形捕获
//! 与座位表持久化。任一墙的来源、过滤座位、卡片分发
//! 与持久化键仍由各自文件给出，一字不改。

use crate::*;
use super::*;

/// Content fingerprint of a merged wall's source lists
/// plus its manual seat list: a structural FNV-1a walk
/// over every record, so any change to a source (or to
/// the seats the merge applies) changes the fingerprint.
/// The walk allocates nothing apart from number
/// formatting and is far cheaper than the merge it
/// guards (the lists cloned, stamped, deduped and
/// sorted).
pub(super) fn merged_sources_fingerprint(
    lists: &[&Vec<Value>],
    seats: &[String],
) -> u64 {
    fn byte(hash: &mut u64, b: u8) {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    fn bytes(hash: &mut u64, bs: &[u8]) {
        for &b in bs {
            byte(hash, b);
        }
    }
    fn num(hash: &mut u64, n: u64) {
        bytes(hash, &n.to_le_bytes());
    }
    fn value(hash: &mut u64, v: &Value) {
        match v {
            Value::Null => byte(hash, 0),
            Value::Bool(b) => {
                byte(hash, 1);
                byte(hash, u8::from(*b));
            }
            Value::Number(n) => {
                byte(hash, 2);
                bytes(hash, n.to_string().as_bytes());
                byte(hash, 0xff);
            }
            Value::String(t) => {
                byte(hash, 3);
                num(hash, t.len() as u64);
                bytes(hash, t.as_bytes());
            }
            Value::Array(items) => {
                byte(hash, 4);
                num(hash, items.len() as u64);
                for item in items {
                    value(hash, item);
                }
            }
            Value::Object(map) => {
                byte(hash, 5);
                num(hash, map.len() as u64);
                for (k, item) in map {
                    num(hash, k.len() as u64);
                    bytes(hash, k.as_bytes());
                    value(hash, item);
                }
            }
        }
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for list in lists {
        num(&mut hash, list.len() as u64);
        for item in list.iter() {
            value(&mut hash, item);
        }
        num(&mut hash, 0x9e37_79b9_7f4a_7c15);
    }
    // The manual seat list is an input of the merge, so
    // it is part of the fingerprint: a drag on the wall
    // must recompute the cached merge on the next read.
    num(&mut hash, seats.len() as u64);
    for id in seats {
        num(&mut hash, id.len() as u64);
        bytes(&mut hash, id.as_bytes());
    }
    num(&mut hash, 0x9e37_79b9_7f4a_7c15);
    hash
}

/// A merged wall's cached entries, shared by Rc: while
/// the fingerprint stands, every caller reads the one
/// merge; any source change recomputes on the next read.
pub(super) fn cached_merged_entries(
    cache: &std::cell::RefCell<Option<(u64, std::rc::Rc<Vec<Value>>)>>,
    fingerprint: u64,
    compute: impl FnOnce() -> Vec<Value>,
) -> std::rc::Rc<Vec<Value>> {
    if let Some((cached_fingerprint, entries)) = &*cache.borrow() {
        if *cached_fingerprint == fingerprint {
            return entries.clone();
        }
    }
    let entries = std::rc::Rc::new(compute());
    *cache.borrow_mut() = Some((fingerprint, entries.clone()));
    entries
}

/// A merged wall's items under its own source filter
/// (`keep`, the wall's filter seats) and search text,
/// shared by the wall render and the selection display
/// order.
pub(super) fn merged_wall_items(
    entries: &std::rc::Rc<Vec<Value>>,
    search: &str,
    keep: impl Fn(&Value) -> bool,
) -> Vec<Value> {
    let query = search.trim().to_lowercase();
    entries
        .iter()
        .filter(|e| keep(e))
        .filter(|e| {
            query.is_empty()
                || crate::workspace_controls::search_text_contains(
                    e.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                    &query,
                )
        })
        .cloned()
        .collect()
}

/// Stamp one source record into a merged set: deduped
/// by entry id (the first — highest-priority — source
/// wins), stamped with `_zone` (source) / `_src` (the
/// chip label), and `_face` when the wall derives one
/// (the org wall; the 全部 wall stamps none).
pub(super) fn stamp_merged_entry(
    seen: &mut std::collections::HashSet<String>,
    out: &mut Vec<Value>,
    item: &Value,
    id: String,
    zone: &str,
    face: Option<&str>,
    label: &str,
) {
    if id.is_empty() || !seen.insert(id) {
        return;
    }
    let mut entry = item.clone();
    entry["_zone"] = json!(zone);
    if let Some(face) = face {
        entry["_face"] = json!(face);
    }
    entry["_src"] = json!(label);
    out.push(entry);
}

/// A merged set's standing order: newest first
/// (updated_ms when a record carries one, else
/// created_ms — no list's records carry an updated
/// stamp today).
pub(super) fn sort_merged_newest_first(out: &mut [Value]) {
    out.sort_by(|a, b| {
        let key = |e: &Value| {
            let updated = i(e, "updated_ms");
            if updated > 0 {
                updated
            } else {
                i(e, "created_ms")
            }
        };
        key(b).cmp(&key(a))
    });
}

/// Re-seat a merged set by the wall's manual seat list
/// (user ruling 2026-12-02: #30's drag, wired to the
/// merged walls): entries the seat list names lead in
/// seat order; the rest keep the newest-first order
/// behind them. A seat naming an entry the wall no
/// longer carries is inert — the next drop rewrites the
/// list from the live order and prunes it.
pub(super) fn apply_manual_seats(out: Vec<Value>, seats: &[String]) -> Vec<Value> {
    if seats.is_empty() {
        return out;
    }
    let mut out = out;
    let mut seated: Vec<Value> = Vec::new();
    for id in seats {
        if let Some(pos) = out
            .iter()
            .position(|e| &App::sr_entry_sel_id(e) == id)
        {
            seated.push(out.remove(pos));
        }
    }
    seated.extend(out);
    seated
}

/// Replace a merged wall's manual seat order, persisted
/// with the client settings under the wall's own key
/// like the filing maps (the setters the order moves run
/// through, so a write can never disagree with a drop
/// about where the order lives).
pub(super) fn persist_merged_seats(
    slot: &mut Vec<String>,
    key: &str,
    seats: Vec<String>,
) {
    if seats == *slot {
        return;
    }
    *slot = seats;
    let mut patch = serde_json::Map::new();
    patch.insert(key.to_string(), json!(slot.clone()));
    save_client_settings(Value::Object(patch));
}

/// The merged walls' render shell: the wall's items in
/// its own ScrollArea (each wall its own salt — the two
/// walls must not share a scroll seat), no zone heading
/// (the content area never names zones, user ruling
/// 2026-11-24; each card's source chip carries its
/// source instead). `to_top` spends a pending
/// return-to-top intent (the org wall's unified landing;
/// the 全部 wall passes false).
pub(super) fn merged_wall_render(
    app: &mut App,
    ui: &mut egui::Ui,
    salt: &str,
    to_top: bool,
    items: &[Value],
    card: impl FnMut(&mut App, &mut egui::Ui, &Value, f32),
) {
    // Wall width measured outside the scroll area
    // (the #30 wrap discipline, 2026-12-11): inside,
    // available_width can ratchet wider than the
    // screen and the grid stops wrapping; the count
    // reads this width and the content is pinned to it.
    let wall_w = ui.available_width().max(1.0);
    egui::ScrollArea::vertical()
        .id_salt(salt)
        // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_max_width(wall_w);
            if to_top {
                ui.scroll_to_cursor(Some(egui::Align::TOP));
            }
            app.showroom_cards(ui, wall_w, items, card);
            // Blank click clears the selection (the
            // shared wall model).
            if blank_click_clear(ui, &app.showroom.frame_rects) {
                clear_wall_selection(ui, &mut app.showroom.selected_card, &mut app.showroom.multi);
                app.page_ref.target.clear();
            }
            // The order drag's drop resolution, run with
            // this frame's card geometry (the content
            // wall's post-render shape); the press watch
            // then ends with the gesture.
            app.all_order_resolve(ui);
            if !ui.input(|i| i.pointer.primary_down()) {
                app.showroom.order_press = None;
            }
        });
}

/// One merged-wall card with the order drag's geometry
/// capture: showroom_card files every card it builds
/// into frame_rects, so the first rect the dispatch
/// adds is this entry's — pair it with the entry's
/// selection id for the resolve. The card dispatch
/// itself (the owning source's own card, its action set
/// and delete semantics) is each wall's own.
pub(super) fn merged_card_with_order_rect(
    app: &mut App,
    ui: &mut egui::Ui,
    item: &Value,
    width: f32,
    card: impl FnOnce(&mut App, &mut egui::Ui, &Value, f32),
) {
    let id = App::sr_entry_sel_id(item);
    card_with_order_rect(app, ui, item, width, id, card);
}

/// The same capture with the caller naming the card's
/// selection id (line B: the home zones' cards key on
/// item_id where the merged stamp is absent, so
/// sr_entry_sel_id cannot read it off the row).
pub(super) fn card_with_order_rect(
    app: &mut App,
    ui: &mut egui::Ui,
    item: &Value,
    width: f32,
    id: String,
    card: impl FnOnce(&mut App, &mut egui::Ui, &Value, f32),
) {
    let built = app.showroom.frame_rects.len();
    card(app, ui, item, width);
    if app.showroom.frame_rects.len() > built {
        let rect = app.showroom.frame_rects[built];
        app.showroom.order_rects.push((id, rect));
    }
}
