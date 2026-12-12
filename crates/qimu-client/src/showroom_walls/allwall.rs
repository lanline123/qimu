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
        merged_wall_items(&self.uni_entries_cached(), &self.showroom.uni_search, |e| {
            match filter {
                1 => s(e, "_zone") == "plaza",
                2 => s(e, "_zone") == "library",
                3 => s(e, "_zone") == "inbox",
                4 => s(e, "_zone") == "groups",
                _ => true,
            }
        })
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
        cached_merged_entries(&self.uni_cache, self.uni_sources_fingerprint(), || {
            self.compute_uni_entries()
        })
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
        merged_sources_fingerprint(
            &[
                &self.local_showroom,
                &self.group_spaces,
                &self.inbox,
                &self.showroom_live,
            ],
            &self.uni_seats,
        )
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
        for item in &self.local_showroom {
            if !showroom_is_canon(item) {
                continue;
            }
            let id = s(item, "id");
            stamp_merged_entry(&mut seen, &mut out, item, id, "library", None, "我的");
        }
        for space in &self.group_spaces {
            if let Some(items) = space["items"].as_array() {
                for item in items {
                    let id = s(item, "item_id");
                    stamp_merged_entry(
                        &mut seen,
                        &mut out,
                        item,
                        id,
                        "groups",
                        None,
                        "群组",
                    );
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
            stamp_merged_entry(&mut seen, &mut out, item, id, "inbox", None, "分享");
        }
        for item in &self.showroom_live {
            let id = s(item, "id");
            stamp_merged_entry(&mut seen, &mut out, item, id, "plaza", None, "组织");
        }
        sort_merged_newest_first(&mut out);
        apply_manual_seats(out, &self.uni_seats)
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
        merged_wall_render(
            self,
            ui,
            "showroom-allwall",
            false,
            &items,
            Self::showroom_uni_card,
        );
    }

    /// One card on the 全部 wall: dispatched to the
    /// owning zone's own card, so the entry keeps its
    /// zone's action set and delete semantics (user
    /// ruling 2026-11-30, restored with the wall).
    pub(crate) fn showroom_uni_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        merged_card_with_order_rect(self, ui, item, width, |app, ui, item, width| {
            match s(item, "_zone").as_str() {
                "library" => app.showroom_local_card(ui, item, width),
                "inbox" | "groups" => app.showroom_shared_card(ui, item, width),
                _ => app.showroom_plaza_card(ui, item, width),
            }
        });
    }
}
