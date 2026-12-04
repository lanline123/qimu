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
pub(super) enum SeqSrc {
    Index { index_id: String, branch: String },
    Pages,
    Unit,
}

pub(super) struct SeqThumbsState {
    /// The page the view was opened from (Index / Content /
    /// Showroom): the view renders, badges and lights only
    /// while this page is the current page.
    pub(super) home: Page,
    /// The host this opening projects from (see SeqSrc).
    pub(super) src: SeqSrc,
    /// The sequence's name (index name / sequence title /
    /// block title) — the identity's middle path segment.
    pub(super) title: String,
    /// The flattened page sequence, from the one standing
    /// resolution (showroom_pages / the target's own pages /
    /// version_pages). Read-only: nothing here is written
    /// back anywhere.
    pub(super) pages: Vec<ShowroomPage>,
    /// 大图预览 (105) context cache: version_id ->
    /// (unit_id, version payload), collected at open from
    /// payloads the client already holds. NOT a second page
    /// resolution — the page set and order come only from
    /// `pages`; this map only supplies the LightState a
    /// tile double-click pushes, the exact construction
    /// the index detail (20.1) entry cards use.
    pub(super) ctx: HashMap<String, (String, Value)>,
    /// The clicked tile (the bar's single-page rule follows
    /// the same selection idiom as the other native walls).
    pub(super) selected: Option<usize>,
    /// The reorder-boundary guidance line under the title
    /// (the view itself offers no drag: ordering belongs to
    /// the owning surface named here).
    pub(super) hint: &'static str,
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
    /// detail, the showroom item collections
    /// (find_showroom_item's universe, share records
    /// included) and the content units' rendition versions.
    /// Shared with the notes slot's Pages builder (view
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
        if let IndexFrame::Detail(d) = self.index.stack.top() {
            Self::collect_ctx(&d.detail, &needed, &mut map);
        }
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
        for item in &self.units {
            let uid = item
                .get("unit")
                .map(|u| s(u, "id"))
                .unwrap_or_default();
            let Some(rends) = item.get("renditions").and_then(Value::as_array)
            else {
                continue;
            };
            for rend in rends {
                let Some(obj) = rend.as_object() else {
                    continue;
                };
                for version in obj.values() {
                    let vid = s(version, "id");
                    if vid.is_empty()
                        || !needed.contains(&vid)
                        || map.contains_key(&vid)
                        || version.get("page_count").is_none()
                    {
                        continue;
                    }
                    map.insert(vid, (uid.clone(), version.clone()));
                }
            }
        }
        map
    }

    /// Build the native thumbnails payload (100) for an
    /// index target (the 索引总览 20's selected index, or
    /// 索引详情 20.1 with no entry picked): the page sequence is
    /// showroom_pages over the index detail payload — the
    /// pinned-version flattening the share / multi-play
    /// resolutions use. The payload is the open detail
    /// frame's own when it already shows this index on this
    /// branch (no refetch of what the user is looking at);
    /// otherwise it is the detail's own GET. Builds WITHOUT
    /// touching the thumbnails slot (the slot discipline:
    /// prepare first — a failed build returns None and the
    /// open view, if any, stays exactly as it was).
    pub(super) fn build_index_thumbs(
        &mut self,
        index_id: &str,
        branch: &str,
        name: &str,
    ) -> Option<SeqThumbsState> {
        let branch = if branch.is_empty() {
            "main".to_string()
        } else {
            branch.to_string()
        };
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d)
                if d.index_id == index_id
                    && (if d.branch.is_empty() {
                        "main".to_string()
                    } else {
                        d.branch.clone()
                    }) == branch =>
            {
                // A switched frame's views follow the
                // switch (langviews line): the payload is
                // the frame's view payload — its synthetic
                // switched rows in place of the original
                // resolution.
                d.view_payload().0
            }
            _ => match self.call_work(
                "GET",
                &format!(
                    "/v1/indexes/{index_id}?branch={}",
                    query_component(&branch)
                ),
                None,
            ) {
                Ok(v) => v,
                Err(e) => {
                    self.msg = format!("打开索引失败：{e}");
                    return None;
                }
            },
        };
        let pages = showroom_pages(&detail);
        let ctx = self.held_ctx(&pages);
        let mut title = s(&detail["index"], "name");
        if title.is_empty() {
            title = name.to_string();
        }
        if title.is_empty() {
            title = "索引".to_string();
        }
        Some(SeqThumbsState {
            home: Page::Index,
            src: SeqSrc::Index {
                index_id: index_id.to_string(),
                branch,
            },
            title,
            pages,
            ctx,
            selected: None,
            hint: "页序按索引条目钉版展平；调整顺序请回索引详情拖动条目卡",
        })
    }

    /// Open the index thumbnails straight into the slot
    /// (build, then replace): the standing opener the
    /// unified bar opener's legacy arms still call. The
    /// slot entry (open_view) builds through
    /// build_index_thumbs itself.
    pub(super) fn open_index_thumbs(
        &mut self,
        index_id: &str,
        branch: &str,
        name: &str,
    ) {
        if let Some(st) = self.build_index_thumbs(index_id, branch, name) {
            self.view_slots.thumbnails = Some(st);
        }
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
    ) -> SeqThumbsState {
        let pages = pages.to_vec();
        let ctx = self.held_ctx(&pages);
        let hint = if self.page == Page::Index {
            "页序按索引条目钉版展平；调整顺序请回索引详情拖动条目卡"
        } else {
            "临时序列，页序来自所选卡片的排列，仅供查看"
        };
        SeqThumbsState {
            home: self.page,
            src: SeqSrc::Pages,
            title: title.to_string(),
            pages,
            ctx,
            selected: None,
            hint,
        }
    }

    /// Open the sequence thumbnails straight into the slot
    /// (build, then replace): the standing opener the
    /// unified bar opener's legacy arms still call.
    pub(super) fn open_pages_thumbs(&mut self, title: &str, pages: &[ShowroomPage]) {
        let st = self.build_pages_thumbs(title, pages);
        self.view_slots.thumbnails = Some(st);
    }

    /// Build the native thumbnails payload for a
    /// wall-context Unit target (20.1's one picked entry, the
    /// 模块墙 30's one picked block): the version's pages in
    /// order via version_pages; a single-page target is a
    /// one-tile wall (the native unit view's rule — the wall
    /// never short-circuits on count). Builds WITHOUT
    /// touching the thumbnails slot (prepare first, see
    /// build_index_thumbs).
    pub(super) fn build_unit_thumbs(
        &self,
        unit_id: &str,
        title: &str,
        version: &Value,
        single_page: bool,
        from: usize,
    ) -> SeqThumbsState {
        let version_id = s(version, "id");
        let pages = if single_page {
            let note = version["scripts"]
                .get(from)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            vec![ShowroomPage {
                version_id: version_id.clone(),
                slot: from,
                note,
            }]
        } else {
            version_pages(version)
        };
        let mut ctx = HashMap::new();
        if !version_id.is_empty() {
            ctx.insert(version_id, (unit_id.to_string(), version.clone()));
        }
        SeqThumbsState {
            home: self.page,
            src: SeqSrc::Unit,
            title: title.to_string(),
            pages,
            ctx,
            selected: None,
            hint: "页序为该版本的页面顺序；调整请到模块详情",
        }
    }

    /// Open the unit thumbnails straight into the slot
    /// (build, then replace): the standing opener the
    /// unified bar opener's legacy arms still call.
    pub(super) fn open_unit_thumbs(
        &mut self,
        unit_id: &str,
        title: &str,
        version: &Value,
        single_page: bool,
        from: usize,
    ) {
        let st = self.build_unit_thumbs(unit_id, title, version, single_page, from);
        self.view_slots.thumbnails = Some(st);
    }

    /// Re-derive an index-hosted opening's tiles from the
    /// detail frame's CURRENT view rows (view projection,
    /// user ruling 2026-12-04 — the thumbnails sibling of
    /// refresh_normal_projection). Runs at the top of every
    /// seq_thumbs_body frame: a language switch landing or
    /// an entry change on the detail is visible here on
    /// the next frame. The clicked tile follows its page
    /// by identity; a page that left falls back to the
    /// nearest valid tile. Pages / Unit openings have no
    /// live host and stand as built. When the detail frame
    /// does not stand (the view outlived its host), the
    /// last derived sequence stands.
    pub(super) fn refresh_seq_thumbs_projection(&mut self) {
        let Some(mut st) = self.view_slots.thumbnails.take() else {
            return;
        };
        if let SeqSrc::Index { index_id, branch } = &st.src {
            let frame_pages = match self.index.stack.top() {
                IndexFrame::Detail(d)
                    if d.index_id == *index_id
                        && (if d.branch.is_empty() {
                            "main".to_string()
                        } else {
                            d.branch.clone()
                        }) == *branch =>
                {
                    let (rows, _) = d.view_rows();
                    Some(showroom_pages_of_rows(rows))
                }
                _ => None,
            };
            if let Some(pages) = frame_pages {
                if !same_page_identities(&pages, &st.pages) {
                    let add = self.held_ctx(&pages);
                    for (k, v) in add {
                        st.ctx.entry(k).or_insert(v);
                    }
                    let sel_id = st
                        .selected
                        .and_then(|i| st.pages.get(i))
                        .map(page_identity);
                    let old_sel = st.selected;
                    st.pages = pages;
                    st.selected = match (&sel_id, old_sel) {
                        (Some(id), _) => st
                            .pages
                            .iter()
                            .position(|p| p.version_id == id.0 && p.slot == id.1)
                            .or_else(|| {
                                old_sel.map(|o| o.min(st.pages.len().saturating_sub(1)))
                            }),
                        (None, o) => o,
                    };
                } else {
                    // Same pages, fresh notes: take the
                    // derivation as it is.
                    st.pages = pages;
                }
            }
        }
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
        // View projection (user ruling 2026-12-04): the
        // tiles re-derive from the host's current payload
        // before anything renders.
        self.refresh_seq_thumbs_projection();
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
        let mut open: Option<(String, Value, usize)> = None;
        // Page margins follow the deck detail page (the
        // standing body frame: top 20 / sides 22 / bottom
        // 14, user ruling 2026-12-01): the frame's top
        // margin replaces this body's own add_space(20),
        // and the row spacing below now runs between rows
        // only, so the last row sits on the frame's 14.
        body_frame().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
            ui.label(
                egui::RichText::new(st.title.clone())
                    .size(18.0)
                    .strong(),
            );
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
            let (cols, cell_w) = showroom_columns(ui, 280.0);
            let inner_w = (cell_w - 4.0).max(120.0);
            for row_start in (0..total).step_by(cols) {
                let row_end = (row_start + cols).min(total);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for idx in row_start..row_end {
                        let page = st.pages[idx].clone();
                        let selected = st.selected == Some(idx);
                        egui::Frame::NONE
                            .fill(palette_color(PANEL_BG))
                            .stroke(egui::Stroke::new(
                                1.5,
                                if selected {
                                    ACCENT
                                } else {
                                    palette_color(LINE_34)
                                },
                            ))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::same(0))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(inner_w);
                                    let title = st
                                        .ctx
                                        .get(&page.version_id)
                                        .map(|(_, v)| {
                                            super::content_detail::page_title(v, page.slot)
                                        })
                                        .unwrap_or_else(|| {
                                            format!(
                                                "第 {} 页",
                                                page.slot + 1
                                            )
                                        });
                                    // Shorter cards on this wall
                                    // (user order 2026-12-03): the
                                    // tile box is 0.72 of the full
                                    // 16:9 height and the slide is
                                    // fitted into it whole (the
                                    // framed_fit variant) — card
                                    // total drops from 165 to
                                    // about 122 at the 280 column
                                    // width, the page itself is
                                    // never cropped.
                                    let response = self
                                        .thumb_response_art_framed_fit(
                                            ui,
                                            &page.version_id,
                                            page.slot,
                                            inner_w,
                                            inner_w * 9.0 / 16.0 * 0.72,
                                            &format!(
                                                "{} / {}",
                                                idx + 1,
                                                total
                                            ),
                                            &title,
                                        );
                                    if response.clicked() {
                                        st.selected = Some(idx);
                                    }
                                    if response.double_clicked() {
                                        if let Some((uid, ver)) = st
                                            .ctx
                                            .get(&page.version_id)
                                        {
                                            open = Some((
                                                uid.clone(),
                                                ver.clone(),
                                                page.slot,
                                            ));
                                        } else {
                                            self.msg = "该页的版本信息未就绪，无法打开预览".into();
                                        }
                                    }
                                    ui.add_space(10.0);
                                });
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
        if let Some((unit_id, version, slot)) = open {
            // The 20.1 entry cards' Light construction: the
            // version payload rides whole — and, since the
            // language modules (phase 1, PLAN §2.6), its bind
            // data rides too, read directly for the unit (it
            // used to ride empty and the sidebar then claimed
            // 暂无其他语言版本 for blocks that have versions).
            let pages = light_pages_of(&version);
            let (bindings, targets, cur_lang) =
                self.light_bind_data(&unit_id, &s(&version, "id"));
            self.overlays
                .retain(|o| !matches!(o, Overlay::Light(_)));
            self.overlays.push(Overlay::Light(LightState {
                unit_id,
                version,
                slot,
                pages,
                index: slot,
                ctx: LightCtx::Plain,
                bindings,
                targets,
                target_index: 0,
                note_edit: None,
                note_edit_focus: false,
                note_mine: false,
                my_note: None,
                my_note_key: None,
                variants: None,
                variants_for: None,
                main_lang: None,
                cur_lang,
                rail_press: None,
                module_sel: None,
                plus_pending: None,
                bind_cut: None,
                lang_menu_open: false,
                lang_input: String::new(),
            }));
        }
    }
}
