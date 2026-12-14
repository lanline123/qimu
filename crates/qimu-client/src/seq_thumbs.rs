//! 序列缩略视图：索引 / 多选临时序列 / 墙面单块的原生 100
//! （缩略视图收敛，用户裁定 2026-11-30）。这三类目标过去走
//! 托管 DeckCraft 排序视图——进程内托管拒绝编辑类视图后只剩
//! 外跳桌面端 sorter，且它不在页码体系里：从索引详情（20.1）
//! 打开时底栏徽标仍停在 20.1，视图换了、号没换。本模块把它们
//! 收敛成本页框内的原生一面：与缩略视图同口径的 280 瓦片墙，
//! 身份 100，Esc/返回逐层折回宿主页。
//!
//! 取页只有既有的一套解析：索引走 showroom_pages（详情载荷
//! 的钉版展平，与分享/多选播放同一份），多选序列接目标自带
//! 的展平页，单块走 version_pages。本视图是只读投影——不注
//! 册任何拖拽机器、不自创页级调序落盘通道（调序属索引详情
//! 20.1 条目层 / 模块详情 31，标题行下的引导文案明示去向）。

use super::*;
use std::collections::{HashMap, HashSet};

/// One open native sequence thumbnails view (the 100
/// convergence): the payload of the thumbnails view slot
/// (view_slots.rs — one instance site-wide, opening a new
/// one closes the old), scoped to its home page — it reads
/// as open only while that page is current, so its badge and
/// its lit bar button never leak onto another page.
/// What a sequence thumbnails opening projects from
/// (view projection, user ruling 2026-12-04): an index
/// opening re-reads its detail frame's current view rows
/// every frame; a Pages / Unit opening's pages ARE the
/// payload (a taken-over selection / a held version
/// document) — no live host stands behind them, so their
/// sequence stands as built.
pub(super) struct SeqThumbsState {
    /// The page the view was opened from (Index / Content /
    /// Showroom): the view renders, badges and lights only
    /// while this page is the current page.
    pub(super) home: Page,
    /// The sequence's name (index name / sequence title /
    /// block title) — the identity's middle path segment.
    pub(super) title: String,
    /// The flattened page sequence, from the one standing
    /// resolution (showroom_pages / the target's own pages /
    /// version_pages). Read-only: nothing here is written
    /// back anywhere.
    pub(super) pages: Vec<ShowroomPage>,
    /// The clicked tile (the bar's single-page rule follows
    /// the same selection idiom as the other native walls).
    pub(super) selected: Option<usize>,
    /// The reorder-boundary guidance line under the title
    /// (the view itself offers no drag: ordering belongs to
    /// the owning surface named here).
    pub(super) hint: &'static str,
    /// The canonical host behind this opening, when one
    /// stands (see CanonViewHost): a language preference
    /// change re-derives the sequence from it whole.
    /// None for a true temporary sequence.
    pub(super) canon_host: Option<CanonViewHost>,
}

impl App {
    /// The sequence thumbnails view is open AND its home is
    /// the current page (the scoping the badge, the lit bar
    /// button, the Light gate and the back chain all share).
    pub(super) fn seq_thumbs_here(&self) -> bool {
        self.view_slots
            .thumbnails
            .as_ref()
            .is_some_and(|st| st.home == self.page)
    }

    /// Fold the sequence thumbnails view away (back / Esc /
    /// a replacing bar view). Returns true when one was open
    /// on the current page and is now closed.
    pub(super) fn close_seq_thumbs(&mut self) -> bool {
        if self.seq_thumbs_here() {
            self.view_slots.thumbnails = None;
            true
        } else {
            false
        }
    }

    /// Collect 大图预览 (105) context for `pages` from one payload's
    /// resolved entries (an index detail payload or a deck
    /// item): version_id -> (unit_id, resolved version).
    /// Entries whose version is not needed, or already
    /// collected, are skipped.
    fn collect_ctx(
        payload: &Value,
        needed: &HashSet<String>,
        map: &mut HashMap<String, (String, Value)>,
    ) {
        let Some(entries) = payload
            .get("resolved_entries")
            .and_then(Value::as_array)
        else {
            return;
        };
        for entry in entries {
            let version = &entry["resolved"];
            let vid = s(version, "id");
            if vid.is_empty()
                || !needed.contains(&vid)
                || map.contains_key(&vid)
            {
                continue;
            }
            map.insert(vid, (s(entry, "unit_id"), version.clone()));
        }
    }

    /// The 大图预览 (105) context for a page sequence, collected from
    /// every payload the client already holds: the open index
    /// detail and the showroom item collections
    /// (find_showroom_item's universe, share records
    /// included; the legacy units cache arm retired with
    /// batch 2). Shared with the notes slot's Pages builder (view
    /// slots, phase 2), whose save base and row titles come
    /// from these same held version payloads.
    pub(super) fn held_ctx(
        &self,
        pages: &[ShowroomPage],
    ) -> HashMap<String, (String, Value)> {
        let needed: HashSet<String> = pages
            .iter()
            .map(|p| p.version_id.clone())
            .collect();
        let mut map: HashMap<String, (String, Value)> = HashMap::new();
        for item in self
            .showroom_pending
            .iter()
            .chain(self.review.records.iter())
            .chain(self.showroom_live.iter())
            .chain(self.local_showroom.iter())
            .chain(self.inbox.iter())
        {
            Self::collect_ctx(item, &needed, &mut map);
        }
        for space in self.group_spaces.iter() {
            if let Some(items) = space["items"].as_array() {
                for item in items {
                    Self::collect_ctx(item, &needed, &mut map);
                }
            }
        }
        map
    }

    /// Build the native thumbnails payload for a
    /// multi-select temporary sequence (a Pages target):
    /// the flattened pages ARE the selection — they are
    /// taken over as the target resolution built them,
    /// never re-resolved. Builds WITHOUT touching the
    /// thumbnails slot (prepare first, see
    /// build_index_thumbs).
    pub(super) fn build_pages_thumbs(
        &self,
        title: &str,
        pages: &[ShowroomPage],
        canon_host: Option<CanonViewHost>,
    ) -> SeqThumbsState {
        let pages = pages.to_vec();
        let hint = if self.page == Page::Index {
            "页序按索引条目钉版展平；调整顺序请回索引详情拖动条目卡"
        } else {
            "临时序列，页序来自所选卡片的排列，仅供查看"
        };
        SeqThumbsState {
            home: self.page,
            title: title.to_string(),
            pages,
            selected: None,
            hint,
            canon_host,
        }
    }

    /// Open the sequence thumbnails straight into the slot
    /// (build, then replace): the standing opener the
    /// unified bar opener's legacy arms still call.
    pub(super) fn open_pages_thumbs_host(
        &mut self,
        title: &str,
        pages: &[ShowroomPage],
        canon_host: Option<CanonViewHost>,
    ) {
        let st = self.build_pages_thumbs(title, pages, canon_host);
        self.close_group_a_siblings(st.home);
        self.view_slots.thumbnails = Some(st);
    }

    /// The sequence thumbnails body: replaces the home
    /// page's body while the view is open (the workspace
    /// dispatch checks seq_thumbs_here first). A Light above
    /// it renders instead of the wall, the ix/ct bodies'
    /// own substitution pattern; the state rides out of
    /// `self` for the render and back in after, the frame
    /// take-out idiom.
    pub(super) fn seq_thumbs_body(&mut self, ui: &mut egui::Ui) {
        if let Some(light_pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::Light(_)))
        {
            let modal_above = light_pos + 1 < self.overlays.len();
            if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                let next = ui
                    .add_enabled_ui(!modal_above, |ui| {
                        self.light_ui(ui, light)
                    })
                    .inner;
                if let Some(back) = next {
                    let at = light_pos.min(self.overlays.len());
                    self.overlays.insert(at, back);
                }
            }
            return;
        }
        let Some(mut st) = self.view_slots.thumbnails.take() else {
            return;
        };
        // A double-clicked page the held legacy context
        // does not cover: the canonical fallback's
        // candidate (line VM) — a module version id is
        // exactly what the legacy context can never hold.
        let mut open_canon: Option<ShowroomPage> = None;
        // Page margins follow the deck detail page (the
        // standing body frame: top 20 / sides 22 / bottom
        // 14, user ruling 2026-12-01): the frame's top
        // margin replaces this body's own add_space(20),
        // and the row spacing below now runs between rows
        // only, so the last row sits on the frame's 14.
        body_frame().show(ui, |ui| {
            // Wall width measured outside the scroll area
            // (the #30 wrap discipline, 2026-12-11): inside,
            // available_width can ratchet wider than the
            // screen and the grid stops wrapping; the count
            // reads this width and the content is pinned to it.
            let wall_w = ui.available_width().max(1.0);
            egui::ScrollArea::vertical()
                // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                .auto_shrink([false, true])
                .show(ui, |ui| {
            ui.set_max_width(wall_w);
            ui.label(title_text(st.title.clone()));
            ui.add_space(6.0);
            // The reorder boundary, stated on the page (the
            // view registers no drag machinery at all: a
            // press on a tile can only click / double-click,
            // so a drag gesture is visibly nothing, never a
            // silent no-op drop and never a stray save).
            ui.label(
                egui::RichText::new(st.hint)
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(14.0);
            if st.pages.is_empty() {
                ui.label(
                    egui::RichText::new("暂无可查看的页面")
                        .color(palette_color(TEXT_WEAK)),
                );
                return;
            }
            let total = st.pages.len();
            let (cols, cell_w) = showroom_columns_for_width(wall_w, 280.0);
            for row_start in (0..total).step_by(cols) {
                let row_end = (row_start + cols).min(total);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for idx in row_start..row_end {
                        let page = st.pages[idx].clone();
                        let selected = st.selected == Some(idx);
                        ui.vertical(|ui| {
                            // The standard page tile (user
                            // ruling 2026-12-04): this wall
                            // draws the deck detail page
                            // wall's tile through
                            // page_tile_captioned — full
                            // column width, full 16:9
                            // height, the selection outline
                            // in the tile's own outer band,
                            // the 第 N 页 caption under it.
                            // The wall's own shorter cards
                            // (the 2026-12-03 fit-box at
                            // 0.72 height, inside a framed
                            // card at width − 4) are retired:
                            // they were this face's alone,
                            // which is exactly why the
                            // index-entered 100 read shorter
                            // and differently styled from
                            // the deck wall and 31.2.
                            let response = self.page_tile_captioned(
                                ui,
                                &page,
                                cell_w,
                                selected,
                                false,
                                idx + 1,
                                11.0,
                                0.0,
                                None,
                            );
                            if response.clicked() {
                                st.selected = Some(idx);
                            }
                            if response.double_clicked() {
                                // The canonical construction
                                // (line VM): the page's version
                                // may be a module version, whose
                                // light is built from the
                                // canonical reads after the body —
                                // only a failure there earns the
                                // not-ready report below. (The
                                // legacy Plain construction that
                                // used to serve held-context
                                // versions retired with the old
                                // model, line XJ.)
                                open_canon = Some(page.clone());
                            }
                        });
                    }
                });
                if row_end < total {
                    ui.add_space(12.0);
                }
            }
            });
        });
        self.view_slots.thumbnails = Some(st);
        if let Some(page) = open_canon {
            // The canonical construction (line VM): on
            // success the light stands; on failure the
            // standing report names the page not ready —
            // the same words the legacy miss always used.
            if !self.open_canonical_light(&page.version_id, page.slot) {
                self.msg = "该页的版本信息未就绪，无法打开预览".into();
            }
        }
    }
}
