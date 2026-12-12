//! 全部墙（恢复）：四源合并集、计数与聚合卡片。
//!
//! 演示墙左侧的「全部」入口在中转模型收敛（2026-12-04）
//! 时随五区并三区退役，用户同日 17:31 点选恢复——本文件
//! 即收敛前 all.rs 的合并机器按原口径复活：四个来源列表
//! （本地演示 / 群组空间 / 收件分享 / 服务器列表）去重
//! 合并成一面墙。与组织墙（all.rs 的两源可见集）并行
//! 存在、互不借读：缓存、座位表、过滤与搜索状态各有
//! 自己的槽（uni_*），组织墙在收敛时接管的 all_* 一族
//! 一字不动。

use crate::*;
use super::*;

impl App {
    /// The 全部 wall's items under the sidebar source
    /// filter and search (uni_wall's own filter), shared
    /// by the wall render and the selection display
    /// order. Filter seats: 1 = 组织， 2 = 我的， 3 =
    /// 分享， 4 = 群组， 0 = the whole merged set. (The
    /// seat-1 source was named 公共 until the 2026-12-06
    /// 23:53 ruling folded the public tier into the
    /// organization source and renamed the row 组织 —
    /// same seat, same `_zone` stamp.)
    pub(crate) fn uni_wall_items(&self) -> Vec<Value> {
        let filter = self.showroom.uni_filter;
        let query = self.showroom.uni_search.trim().to_lowercase();
        self.uni_entries_cached()
            .iter()
            .filter(|e| match filter {
                1 => s(e, "_zone") == "plaza",
                2 => s(e, "_zone") == "library",
                3 => s(e, "_zone") == "inbox",
                4 => s(e, "_zone") == "groups",
                _ => true,
            })
            .filter(|e| query.is_empty() || s(e, "title").to_lowercase().contains(&query))
            .cloned()
            .collect()
    }

    /// The 全部 wall's merged entries, through its own
    /// cache (`uni_cache`): while the four source lists
    /// stand, every caller — the sidebar counts, the wall
    /// list, the selection order, the deck-bar delete
    /// resolution — reads the one merge computed by
    /// `compute_uni_entries`; any source change (a
    /// refresh replacing a list, an in-place edit)
    /// changes the fingerprint and the next read
    /// recomputes. This owned-Vec form serves the
    /// on-demand callers; the per-frame callers read the
    /// cache through `uni_entries_cached` directly,
    /// without cloning the list.
    pub(crate) fn uni_entries(&self) -> Vec<Value> {
        self.uni_entries_cached().as_ref().clone()
    }

    /// The cached merge itself, shared by Rc: see
    /// `uni_entries`.
    pub(crate) fn uni_entries_cached(&self) -> std::rc::Rc<Vec<Value>> {
        let fingerprint = self.uni_sources_fingerprint();
        if let Some((cached_fingerprint, entries)) = &*self.uni_cache.borrow() {
            if *cached_fingerprint == fingerprint {
                return entries.clone();
            }
        }
        let entries = std::rc::Rc::new(self.compute_uni_entries());
        *self.uni_cache.borrow_mut() = Some((fingerprint, entries.clone()));
        entries
    }

    /// Content fingerprint of the four 全部 source
    /// lists: a structural FNV-1a walk over every record
    /// (the group spaces' nested items included), so any
    /// change to any source changes the fingerprint. The
    /// walk allocates nothing apart from number
    /// formatting and is far cheaper than the merge it
    /// guards (four lists cloned, stamped, deduped and
    /// sorted).
    pub(crate) fn uni_sources_fingerprint(&self) -> u64 {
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
        for list in [
            &self.local_showroom,
            &self.group_spaces,
            &self.inbox,
            &self.showroom_live,
        ] {
            num(&mut hash, list.len() as u64);
            for item in list {
                value(&mut hash, item);
            }
            num(&mut hash, 0x9e37_79b9_7f4a_7c15);
        }
        // The manual seat list is an input of the merge
        // (compute_uni_entries applies it), so it is part
        // of the fingerprint: a drag on the 全部 wall
        // must recompute the cached merge on the next
        // read.
        num(&mut hash, self.uni_seats.len() as u64);
        for id in &self.uni_seats {
            num(&mut hash, id.len() as u64);
            bytes(&mut hash, id.as_bytes());
        }
        num(&mut hash, 0x9e37_79b9_7f4a_7c15);
        hash
    }

    /// The 全部 wall's merged entries (user ruling
    /// 2026-11-30, restored 2026-12-04): the zones'
    /// loaded showroom entries in one list, deduped by
    /// entry id — a share record's entry id is its
    /// `item_id`, the other lists carry it in `id`.
    /// Ownership priority 我的 > 群组 > 分享 > 组织： the
    /// highest-priority zone's record wins, and the
    /// winner is stamped with `_zone` / `_src` so the
    /// wall renders it with its owning zone's card and
    /// the tag row carries the source chip. Sorted
    /// newest first (updated_ms when a record carries
    /// one, else created_ms — no list's records carry an
    /// updated stamp today), then re-seated by the wall's
    /// manual seat list when one stands (see uni_seats).
    /// The library zone contributes its own canonical
    /// showroom rows (local_showroom, canon-anchored
    /// only — line VX, plan VG item 4): its 收藏 are
    /// references into the other zones' entries (already
    /// represented by the owning records), and its
    /// 缓存 / 组装 are a local cache list and assembly
    /// records, not showroom entries. The organization
    /// source is the P0 org + dept buckets
    /// (showroom_live; the public tier rides the org
    /// bucket — user ruling 2026-12-06 23:53).
    pub(crate) fn compute_uni_entries(&self) -> Vec<Value> {
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<Value> = Vec::new();
        let mut push = |item: &Value, id: String, zone: &str, label: &str| {
            if id.is_empty() || !seen.insert(id) {
                return;
            }
            let mut entry = item.clone();
            entry["_zone"] = json!(zone);
            entry["_src"] = json!(label);
            out.push(entry);
        };
        for item in &self.local_showroom {
            if !showroom_is_canon(item) {
                continue;
            }
            let id = s(item, "id");
            push(item, id, "library", "我的");
        }
        for space in &self.group_spaces {
            if let Some(items) = space["items"].as_array() {
                for item in items {
                    let id = s(item, "item_id");
                    push(item, id, "groups", "群组");
                }
            }
        }
        for item in &self.inbox {
            // Legacy share records do not present (the
            // inbox wall's own filter).
            if !self.share_is_canon(item) {
                continue;
            }
            let id = s(item, "item_id");
            push(item, id, "inbox", "分享");
        }
        for item in &self.showroom_live {
            let id = s(item, "id");
            push(item, id, "plaza", "组织");
        }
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
        // Manual seats (user ruling 2026-12-02: #30's
        // drag, wired to the merged wall): entries the
        // seat list names lead in seat order; the rest
        // keep the newest-first order behind them. A seat
        // naming an entry the wall no longer carries is
        // inert — the next drop rewrites the list from
        // the live order and prunes it.
        if !self.uni_seats.is_empty() {
            let mut seated: Vec<Value> = Vec::new();
            for id in &self.uni_seats {
                if let Some(pos) = out
                    .iter()
                    .position(|e| &Self::sr_entry_sel_id(e) == id)
                {
                    seated.push(out.remove(pos));
                }
            }
            seated.extend(out);
            return seated;
        }
        out
    }

    /// Per-filter entry counts for the 全部 sidebar
    /// rows, after the wall's dedupe: [全部， 组织，
    /// 我的， 分享， 群组].
    pub(crate) fn uni_counts(&self) -> [usize; 5] {
        let entries = self.uni_entries_cached();
        let mut counts = [0usize; 5];
        counts[0] = entries.len();
        for e in entries.iter() {
            match s(e, "_zone").as_str() {
                "plaza" => counts[1] += 1,
                "library" => counts[2] += 1,
                "inbox" => counts[3] += 1,
                "groups" => counts[4] += 1,
                _ => {}
            }
        }
        counts
    }

    /// The 全部 wall: the merged entries under the
    /// sidebar's source filter and search text. No zone
    /// heading — the content area never names zones
    /// (user ruling 2026-11-24); each card's source chip
    /// carries its zone instead. (Its own ScrollArea
    /// salt: the org wall inherited "showroom-all" at
    /// the convergence, and the two walls must not share
    /// a scroll seat.)
    pub(crate) fn uni_wall(&mut self, ui: &mut egui::Ui) {
        let items = self.showroom_wall_search_filter(self.uni_wall_items());
        // Wall width measured outside the scroll area
        // (the #30 wrap discipline, 2026-12-11): inside,
        // available_width can ratchet wider than the
        // screen and the grid stops wrapping; the count
        // reads this width and the content is pinned to it.
        let wall_w = ui.available_width().max(1.0);
        egui::ScrollArea::vertical()
            .id_salt("showroom-allwall")
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            ui.set_max_width(wall_w);
                self.showroom_cards(ui, wall_w, &items, Self::showroom_uni_card);
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
                // The order drag's drop resolution, run
                // with this frame's card geometry (the
                // content wall's post-render shape); the
                // press watch then ends with the gesture.
                self.all_order_resolve(ui);
                if !ui.input(|i| i.pointer.primary_down()) {
                    self.showroom.order_press = None;
                }
            });
    }

    /// One card on the 全部 wall: dispatched to the
    /// owning zone's own card, so the entry keeps its
    /// zone's action set and delete semantics (user
    /// ruling 2026-11-30, restored with the wall).
    pub(crate) fn showroom_uni_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        // The order drag's geometry: showroom_card files
        // every card it builds into frame_rects, so the
        // first rect this dispatch adds is this entry's —
        // pair it with the entry's selection id for the
        // resolve.
        let built = self.showroom.frame_rects.len();
        match s(item, "_zone").as_str() {
            "library" => self.showroom_local_card(ui, item, width),
            "inbox" | "groups" => self.showroom_shared_card(ui, item, width),
            _ => self.showroom_plaza_card(ui, item, width),
        }
        if self.showroom.frame_rects.len() > built {
            let rect = self.showroom.frame_rects[built];
            self.showroom
                .order_rects
                .push((Self::sr_entry_sel_id(item), rect));
        }
    }
}
