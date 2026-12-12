//! 组织墙的合并集机器：可见集推导与组织卡片。
//!
//! 文件与函数保留 `all_*` 命名（合并集的缓存、座位表与
//! 持久化键都以此为名，改名即丢用户数据），语义已按
//! 中转模型收敛（2026-12-04）：合并集不再是四区列表的
//! 拼接，而是**账号可见的组织内容集**——线 VX 起其
//! 唯一来源是 P0 通道的组织/部门两桶（showroom_live，
//! 服务端已按账号访问过滤），每条按其发布范围派生
//! 所属面（`_face`：org = 全组织面 / dept = 部门面），
//! 来源记在 `_zone` / `_src`。群组范围演示自 2026-12-06
//! 23:52 裁定起归顶层群组区，不进此集；本地层（我的）
//! 与分享通道（分享给我的）各有其墙，亦不进此集。

use crate::*;
use super::*;

impl App {
    /// The face a live (server-listed) item presents on
    /// the org wall, derived at merge time from its
    /// publication scope (the §7.8 publication tiers the
    /// P0 channel's buckets name): `org_public` and
    /// `parent_org` — and the empty scope of rows
    /// published before scopes existed, which were
    /// org-visible by construction — are the 全组织面;
    /// every restricted tier (`dept` / `dept_sub` dept
    /// anchors, `users:` named members, `private`) is the
    /// 部门面 in the two-face presentation: visible to a
    /// bounded audience, not the whole organisation.
    pub(crate) fn org_face_of(item: &Value) -> &'static str {
        match s(item, "scope").as_str() {
            "" | "org_public" | "parent_org" => "org",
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
    /// standing scope filter and search (org_wall's own
    /// filter), shared by the wall render and the
    /// selection display order. Filter seats: 1 = 全组织面
    /// (live items of the org face), 2 = 部门面 (live
    /// items of the dept face); the sidebar rows that set
    /// them were deleted (user ruling 2026-12-06 23:54),
    /// so the filter stands at 0 (the whole set) in
    /// practice — the seats stay as the wall's own seam.
    pub(crate) fn all_wall_items(&self) -> Vec<Value> {
        let filter = self.showroom.all_filter;
        merged_wall_items(
            &self.all_zone_entries_cached(),
            &self.showroom.all_search,
            |e| match filter {
                1 => s(e, "_face") == "org",
                2 => s(e, "_face") == "dept" && s(e, "_zone") == "plaza",
                _ => true,
            },
        )
    }

    /// Resolve a wall selection id to the deck the deck
    /// bar's views play: the live / local / pending item
    /// of that id, else the inbox or group share record
    /// carrying it as its item_id.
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
    /// shared cache (`all_zone_cache`): while the source
    /// list stands, every caller — the wall list, the
    /// selection order, the deck-bar delete resolution —
    /// reads the one merge computed by
    /// `compute_all_zone_entries`; any source change (a
    /// refresh replacing the list, an in-place edit)
    /// changes the fingerprint and the next read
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
        cached_merged_entries(
            &self.all_zone_cache,
            self.all_zone_sources_fingerprint(),
            || self.compute_all_zone_entries(),
        )
    }

    /// Content fingerprint of the org visible set's
    /// source list: a structural FNV-1a walk over every
    /// record, so any change to the source changes the
    /// fingerprint. The walk allocates nothing apart from
    /// number formatting and is far cheaper than the merge
    /// it guards (the list cloned, stamped, deduped and
    /// sorted).
    pub(crate) fn all_zone_sources_fingerprint(&self) -> u64 {
        merged_sources_fingerprint(&[&self.showroom_live], &self.all_wall_seats)
    }

    /// The org wall's derived visible set (org slice
    /// convergence, 2026-12-04; single source since line
    /// VX): the organisation content the signed-in
    /// account can see, in one list, deduped by entry id
    /// (the server list carries it in `id`). One source:
    /// the P0 channel's org + dept buckets as landed in
    /// `showroom_live` (already access-filtered by the
    /// server for this account; each item's face derived
    /// from its publication scope by `org_face_of`), each
    /// entry stamped with `_zone` (source) / `_face`
    /// (derived face) / `_src` (the chip label) so the
    /// wall renders it with its source's card and the tag
    /// row carries the source chip. Group-scope
    /// publications are NOT a source any more: they stand
    /// on the group zone's own wall (user ruling
    /// 2026-12-06 23:52). Sorted newest first (updated_ms
    /// when a record carries one, else created_ms — no
    /// list's records carry an updated stamp today), then
    /// re-seated by the wall's manual seat list when one
    /// stands (see all_wall_seats). The local layer and
    /// the share inbox are NOT sources either: local
    /// decks live on the library wall, shares on the
    /// inbox wall — the two layers stay unmerged
    /// (relay model §3).
    pub(crate) fn compute_all_zone_entries(&self) -> Vec<Value> {
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<Value> = Vec::new();
        for item in &self.showroom_live {
            let id = s(item, "id");
            let face = Self::org_face_of(item);
            let label = if face == "org" { "全组织" } else { "部门" };
            stamp_merged_entry(
                &mut seen,
                &mut out,
                item,
                id,
                "plaza",
                Some(face),
                label,
            );
        }
        sort_merged_newest_first(&mut out);
        apply_manual_seats(out, &self.all_wall_seats)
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
        let items = self.showroom_wall_search_filter(self.all_wall_items());
        merged_wall_render(
            self,
            ui,
            "showroom-all",
            to_top,
            &items,
            Self::showroom_org_card,
        );
    }

    /// One card on the org wall: the merged set's single
    /// source renders every entry with the server list's
    /// own card (its action set and delete semantics —
    /// user ruling 2026-11-30, carried over the
    /// convergence).
    pub(crate) fn showroom_org_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        merged_card_with_order_rect(self, ui, item, width, |app, ui, item, width| {
            app.showroom_plaza_card(ui, item, width)
        });
    }
}
