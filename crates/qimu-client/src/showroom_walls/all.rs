//! 组织墙的合并集机器：可见集推导、计数与组织卡片。
//!
//! 文件与函数保留 `all_*` 命名（合并集的缓存、座位表与
//! 持久化键都以此为名，改名即丢用户数据），语义已按
//! 中转模型收敛（2026-12-04）：合并集不再是四区列表的
//! 拼接，而是**账号可见的组织内容集**——服务器列表
//! （showroom_live，服务器已按账号访问过滤）与群组空间
//! 条目两源去重合并，每条按其发布范围派生所属面
//! （`_face`：org = 全组织面 / dept = 部门面），来源记
//! 在 `_zone` / `_src`。本地层（我的）与分享通道
//! （分享给我的）各有其墙，不进此集。

use crate::*;
use super::*;

impl App {
    /// The face a live (server-listed) item presents on
    /// the org wall, derived at merge time from its
    /// publication scope (org-model vocabulary, the same
    /// one `scope_label` reads): `org_public` — and the
    /// empty scope of rows published before scopes existed,
    /// which were org-visible by construction — is the
    /// 全组织面; every restricted scope (`scoped:` dept
    /// anchors, `users:` named members, `private`) is the
    /// 部门面 in the two-face presentation: visible to a
    /// bounded audience, not the whole organisation. When
    /// the visibility-derivation line lands its server-side
    /// computation, this client derivation is replaced by
    /// the server's answer; the stamp shape stays.
    pub(crate) fn org_face_of(item: &Value) -> &'static str {
        match s(item, "scope").as_str() {
            "" | "org_public" => "org",
            _ => "dept",
        }
    }
    /// Whether an inbox share already sits in my library:
    /// the server's own in_library flag, or a library entry
    /// pointing at the same item — the one predicate behind
    /// the inbox card's 已在我的库 chip and the sidebar's
    /// 待保存 count (user ruling 2026-11-30).
    pub(crate) fn share_in_library(&self, item: &Value) -> bool {
        item["in_library"] == true
            || self
                .library_refs
                .iter()
                .any(|entry| entry["item_id"] == item["item_id"])
    }

    /// The org wall's merged-mode items under the
    /// sidebar scope filter and search (org_wall's own
    /// filter), shared by the wall render and the
    /// selection display order. Filter seats: 1 = 全组织面
    /// (live items of the org face), 2 = 部门面 (live
    /// items of the dept face), 3 = group spaces; the
    /// group-focus render reads the active group directly
    /// and does not pass through here.
    pub(crate) fn all_wall_items(&self) -> Vec<Value> {
        let filter = self.showroom.all_filter;
        let query = self.showroom.all_search.trim().to_lowercase();
        self.all_zone_entries_cached()
            .iter()
            .filter(|e| match filter {
                1 => s(e, "_face") == "org",
                2 => s(e, "_face") == "dept" && s(e, "_zone") == "plaza",
                3 => s(e, "_zone") == "groups",
                _ => true,
            })
            .filter(|e| query.is_empty() || s(e, "title").to_lowercase().contains(&query))
            .cloned()
            .collect()
    }

    /// Resolve a wall selection id to the deck the deck
    /// bar's views play: the live / local / pending item
    /// of that id, else the inbox or group share record
    /// carrying it as its item_id (a share record carries
    /// its own resolved page list — showroom_pages reads
    /// it, the same call the shared card's page count
    /// uses).
    pub(crate) fn sr_resolve_item(&self, id: &str) -> Option<Value> {
        if let Some(item) = self.find_showroom_item(id) {
            return Some(item);
        }
        self.inbox
            .iter()
            .find(|x| s(x, "item_id") == id)
            .cloned()
            .or_else(|| {
                self.group_spaces.iter().find_map(|space| {
                    space["items"]
                        .as_array()?
                        .iter()
                        .find(|x| s(x, "item_id") == id)
                        .cloned()
                })
            })
    }

    /// The org wall's merged visible set, through the
    /// shared cache (`all_zone_cache`): while the two
    /// source lists stand, every caller — the sidebar
    /// counts, the wall list, the selection order, the
    /// deck-bar delete resolution — reads the one merge
    /// computed by `compute_all_zone_entries`; any source
    /// change (a refresh replacing a list, an in-place
    /// edit) changes the fingerprint and the next read
    /// recomputes. This owned-Vec form serves the
    /// on-demand callers; the per-frame callers read the
    /// cache through `all_zone_entries_cached` directly,
    /// without cloning the list.
    pub(crate) fn all_zone_entries(&self) -> Vec<Value> {
        self.all_zone_entries_cached().as_ref().clone()
    }

    /// The cached merge itself, shared by Rc: see
    /// `all_zone_entries`.
    pub(crate) fn all_zone_entries_cached(&self) -> std::rc::Rc<Vec<Value>> {
        let fingerprint = self.all_zone_sources_fingerprint();
        if let Some((cached_fingerprint, entries)) = &*self.all_zone_cache.borrow() {
            if *cached_fingerprint == fingerprint {
                return entries.clone();
            }
        }
        let entries = std::rc::Rc::new(self.compute_all_zone_entries());
        *self.all_zone_cache.borrow_mut() = Some((fingerprint, entries.clone()));
        entries
    }

    /// Content fingerprint of the org visible set's two
    /// source lists: a structural FNV-1a walk over every
    /// record (the group spaces' nested items included),
    /// so any change to either source changes the
    /// fingerprint. The walk allocates nothing apart from
    /// number formatting and is far cheaper than the merge
    /// it guards (two lists cloned, stamped, deduped and
    /// sorted).
    pub(crate) fn all_zone_sources_fingerprint(&self) -> u64 {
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
        for list in [&self.group_spaces, &self.showroom_live] {
            num(&mut hash, list.len() as u64);
            for item in list {
                value(&mut hash, item);
            }
            num(&mut hash, 0x9e37_79b9_7f4a_7c15);
        }
        // The manual seat list is an input of the merge
        // (compute_all_zone_entries applies it), so it is
        // part of the fingerprint: a drag on #10 must
        // recompute the cached merge on the next read.
        num(&mut hash, self.all_wall_seats.len() as u64);
        for id in &self.all_wall_seats {
            num(&mut hash, id.len() as u64);
            bytes(&mut hash, id.as_bytes());
        }
        num(&mut hash, 0x9e37_79b9_7f4a_7c15);
        hash
    }

    /// The org wall's derived visible set (org slice
    /// convergence, 2026-12-04): the organisation content
    /// the signed-in account can see, in one list, deduped
    /// by entry id — a group-space record's entry id is
    /// its `item_id`, the server list carries it in `id`.
    /// Two sources, one derivation: the server showroom
    /// list (already access-filtered by the server for
    /// this account; each item's face derived from its
    /// publication scope by `org_face_of`) and the group
    /// spaces' items (membership-bounded, hence the dept
    /// face). Ownership priority 群组 > 服务器列表: a
    /// group record wins over the same deck's list record
    /// (the merged wall's standing priority, kept), and
    /// the winner is stamped with `_zone` (source) /
    /// `_face` (derived face) / `_src` (the chip label) so
    /// the wall renders it with its source's card and the
    /// tag row carries the source chip. Sorted newest
    /// first (updated_ms when a record carries one, else
    /// created_ms — no list's records carry an updated
    /// stamp today), then re-seated by the wall's manual
    /// seat list when one stands (see all_wall_seats). The
    /// local layer and the share inbox are NOT sources:
    /// local decks live on the library wall, shares on
    /// the inbox wall — the two layers stay unmerged
    /// (relay model §3).
    pub(crate) fn compute_all_zone_entries(&self) -> Vec<Value> {
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<Value> = Vec::new();
        let mut push = |item: &Value, id: String, zone: &str, face: &str, label: &str| {
            if id.is_empty() || !seen.insert(id) {
                return;
            }
            let mut entry = item.clone();
            entry["_zone"] = json!(zone);
            entry["_face"] = json!(face);
            entry["_src"] = json!(label);
            out.push(entry);
        };
        for space in &self.group_spaces {
            if let Some(items) = space["items"].as_array() {
                for item in items {
                    let id = s(item, "item_id");
                    push(item, id, "groups", "dept", "群组");
                }
            }
        }
        for item in &self.showroom_live {
            let id = s(item, "id");
            let face = Self::org_face_of(item);
            let label = if face == "org" { "全组织" } else { "部门" };
            push(item, id, "plaza", face, label);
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
        // Manual seats (user ruling 2026-12-02: #30's drag,
        // wired to #10): entries the seat list names lead
        // in seat order; the rest keep the newest-first
        // order behind them. A seat naming an entry the
        // wall no longer carries is inert — the next drop
        // rewrites the list from the live order and prunes
        // it.
        if !self.all_wall_seats.is_empty() {
            let mut seated: Vec<Value> = Vec::new();
            for id in &self.all_wall_seats {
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

    /// Per-filter entry counts for the org sidebar's
    /// scope rows, after the wall's dedupe: [全部, 全组织,
    /// 部门, 群组] — the same seats `all_wall_items`
    /// filters by.
    pub(crate) fn all_zone_counts(&self) -> [usize; 4] {
        let entries = self.all_zone_entries_cached();
        let mut counts = [0usize; 4];
        counts[0] = entries.len();
        for e in entries.iter() {
            match (s(e, "_face").as_str(), s(e, "_zone").as_str()) {
                ("org", _) => counts[1] += 1,
                ("dept", "plaza") => counts[2] += 1,
                (_, "groups") => counts[3] += 1,
                _ => {}
            }
        }
        counts
    }

    /// The org wall's merged mode: the derived visible
    /// set under the sidebar's scope filter and search
    /// text. No zone heading — the content area never
    /// names zones (user ruling 2026-11-24); each card's
    /// source chip carries its face instead.
    pub(crate) fn org_wall(&mut self, ui: &mut egui::Ui) {
        // The unified landing's intent, when the merged
        // presentation is the one standing (user ruling
        // 2026-12-05): the org tree's 全部 row is the only
        // click that lands here — its Some(None) is spent
        // as a return to the top, in the shared idiom. A
        // folder click never reaches this render with an
        // intent pending: the selection routes org_view to
        // the grouped presentation first.
        let to_top = matches!(self.showroom.folder_scroll.take(), Some(None));
        let items = self.all_wall_items();
        egui::ScrollArea::vertical()
            .id_salt("showroom-all")
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if to_top {
                    ui.scroll_to_cursor(Some(egui::Align::TOP));
                }
                self.showroom_cards(ui, &items, Self::showroom_org_card);
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
                // The order drag's drop resolution, run with
                // this frame's card geometry (the content
                // wall's post-render shape); the press watch
                // then ends with the gesture.
                self.all_order_resolve(ui);
                if !ui.input(|i| i.pointer.primary_down()) {
                    self.showroom.order_press = None;
                }
            });
    }

    /// One card on the org wall: dispatched to the owning
    /// source's own card, so the entry keeps its source's
    /// action set and delete semantics (user ruling
    /// 2026-11-30, carried over the convergence).
    pub(crate) fn showroom_org_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        // The order drag's geometry: showroom_card files
        // every card it builds into frame_rects, so the
        // first rect this dispatch adds is this entry's —
        // pair it with the entry's selection id for the
        // resolve.
        let built = self.showroom.frame_rects.len();
        match s(item, "_zone").as_str() {
            "groups" => self.showroom_shared_card(ui, item, width),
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
