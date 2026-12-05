//! The bottom fixed bar (prototype #deckBar): the bar frame
//! (page-number chip, selection count, clipboard chip), its
//! resident action group, and the handlers those buttons and
//! their keyboard mirrors run — view switching, save / publish
//! / submit, back, delete, undo / redo.
//!
//! Split out of shell.rs (2026-11-30, pure move — no behaviour change).
//!
//! 子模块划分（2026-12-03 拆分，纯搬移、零行为改动）：
//! - `export` — 导出组装：墙 / 索引 / 单元三路导出的字节生成与批量导出步进。
//! - `actions` — 底栏常驻动作组（`deckbar_actions`）、占位钮与保存块。
//! - `publish` — 发布 / 提交：发布块、提交索引到本地演示厅、申请公开。
//! - `keys` — 键盘镜像：返回 / 删除 / 撤销 / 重做 / 粘贴 / 剪切 / 复制 / Esc。
//! - `delete` — 删除结算：底栏删除目标的计算与执行。
//! 新功能落点规矩：新底栏按钮的动作进 actions、其键盘镜像进 keys；新导出路先进 export；发布 / 提交进 publish；不回填 mod.rs。

use super::*;

mod export;
mod actions;
mod publish;
mod keys;
mod delete;
pub(crate) use export::*;
pub(crate) use actions::*;
pub(crate) use publish::*;
pub(crate) use keys::*;
pub(crate) use delete::*;

/// Which content face's page selection the bottom bar's
/// export buttons act on (#30 / #31 / #105, user ruling
/// 2026-12-02) — see App::unit_export_context.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UnitExportCtx {
    /// An open #105 light in Unit context.
    Light,
    /// The #31 unit detail frame.
    Unit,
    /// The #30 pages wall, with a card selection standing.
    Wall,
}

/// One target of a wall export (user ruling 2026-12-02:
/// the bottom bar's 导出 PPTX / 导出 PDF act on the wall
/// selection — one selected card exports its one file, a
/// multi-selection exports one file per card in wall
/// display order).
#[derive(Clone)]
pub(super) enum WallExportItem {
    /// A showroom deck resolved from a #10 wall card: the
    /// item the existing deck export chains key on (its id
    /// and title are all they read).
    Deck(Value),
    /// An index picked on the #20 overview: exported whole
    /// through the index assembly chain (main branch, notes
    /// included — the bar's standing export discipline).
    Index { id: String, name: String },
}

impl WallExportItem {
    /// The card's display name: the batch summary's label
    /// for this file and the source of its file stem.
    pub(super) fn label(&self) -> String {
        match self {
            WallExportItem::Deck(item) => s(item, "title"),
            WallExportItem::Index { name, .. } => name.clone(),
        }
    }
}

/// A running wall batch export: the files still to write,
/// each with its collision-free destination inside the one
/// directory the user picked when the batch was set up.
/// Drained one item per frame by the deck bar (see
/// export_batch_step), so the bar shows progress and the
/// two export buttons stay greyed until it finishes.
pub(super) struct ExportBatch {
    /// "pptx" | "pdf" — every file in a batch shares a kind.
    pub(super) kind: &'static str,
    pub(super) dir: std::path::PathBuf,
    pub(super) queue: std::collections::VecDeque<(WallExportItem, std::path::PathBuf)>,
    pub(super) total: usize,
    pub(super) done: usize,
    pub(super) failed: Vec<(String, String)>,
}

/// A batch export's file stem from a deck title / index
/// name: path-hostile characters become spaces. The
/// single-export dialog path keeps the raw name (the OS
/// dialog arbitrates it there); a batch lands unattended,
/// so its names must be safe by construction.
fn sanitize_export_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if (c as u32) < 0x20 => ' ',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        "未命名".to_string()
    } else {
        cleaned
    }
}

impl App {
    /// Bottom-bar action group (prototype #deckBar .deckbar-acts):
    /// resident icon buttons, separator-grouped, present on every
    /// page; a button whose target does not exist in the current
    /// context is greyed and inert — the same availability model
    /// as the toolbar's two resident groups. The full-set ruling
    /// (2026-11-24: the bottom-bar buttons are the user's picked
    /// set, none may be dropped) keeps every prototype slot:
    /// slots whose feature is not built yet render as
    /// placeholder entries (see deckbar_placeholder) and
    /// light up one by one as their features land. Called inside
    /// the footer's right-to-left
    /// layout, so buttons are added right-to-left: sdClose first,
    /// sdShare last.
    /// Switch the open deck chain to one of its view pages
    /// (user ruling 2026-11-30: the views are pages — #211
    /// thumbnails / #216 normal / #212 notes — and switching
    /// views is changing pages). Returns true when a deck
    /// view page was on top and the switch is underway; false
    /// when no deck chain is open (the wall), leaving the
    /// caller to the unified view opener.
    ///
    /// Thumbnails no longer routes through here (view slots
    /// phase 1), Notes no longer routes through here
    /// either (phase 2), and Normal no longer routes
    /// through here either (phase 4): all three views are
    /// slots opened via open_view, and their chain-internal
    /// moves live in their slot entries, scoped to their
    /// home pages. This switch therefore serves nothing any
    /// more - every request reports "no chain" and falls
    /// through to the unified opener. (The parking field
    /// deck_page_pending lost its last writer with the
    /// frame crossings; its consumer in showroom_body is
    /// inert and retires with the field.)
    fn deck_chain_switch(&mut self, _page: DeckView) -> bool {
        false
    }

    /// The bar's view target resolution (views unification,
    /// user rulings 2026-11-25 / 2026-11-30: any page's
    /// selection feeds all five views — a deck or an index
    /// plays its whole page sequence, a content block its
    /// version's pages in order, a single page just itself,
    /// and a multi-selection on a wall or in an index detail
    /// plays as a temporary page sequence in display order).
    /// Two scopes: the standing resolution (page_scoped =
    /// false) prefers the open deck — the snapshot's deck,
    /// wherever the user currently stands — and feeds the
    /// bar's deck actions and, until their kinds migrate,
    /// the other view buttons. The page-scoped resolution
    /// (page_scoped = true) lets the open deck count only
    /// on the showroom page itself: off it, a deck chain
    /// left open on the showroom stack must not hijack the
    /// current page's own selection (the cross-page swallow
    /// the view-slots definition retires). The thumbnails
    /// button resolves page-scoped since phase 1; the other
    /// buttons adopt the scoped resolution as their kinds
    /// migrate into their slots.
    fn bar_view_target(
        &self,
        item: &Option<Value>,
        pages: &Option<Vec<ShowroomPage>>,
        from: usize,
        page_scoped: bool,
    ) -> Option<BarViewTarget> {
        if item.is_some() && (!page_scoped || self.page == Page::Showroom) {
            Some(BarViewTarget::Showroom {
                item: item.clone().unwrap(),
                pages: pages.clone().unwrap(),
                from,
            })
        } else if self.page == Page::Showroom {
            let anchor_target = self
                .showroom
                .selected_card
                .as_deref()
                .and_then(|id| self.find_showroom_item(id))
                .map(|item| BarViewTarget::Showroom {
                    pages: showroom_pages(&item),
                    item,
                    from: 0,
                });
            if !self.showroom.multi.is_empty() {
                // Multi-select play (user ruling
                // 2026-11-30): the picked decks play as one
                // temporary page sequence in click order.
                // Decks that no longer resolve drop out; if
                // none do, the target falls back to the
                // anchor card's deck.
                let mut pages: Vec<ShowroomPage> = Vec::new();
                let mut decks = 0usize;
                let mut only_title = String::new();
                for id in &self.showroom.multi {
                    if let Some(item) = self.sr_resolve_item(id) {
                        let deck_pages = showroom_pages(&item);
                        if !deck_pages.is_empty() {
                            decks += 1;
                            only_title = s(&item, "title");
                            pages.extend(deck_pages);
                        }
                    }
                }
                if pages.is_empty() {
                    anchor_target
                } else {
                    Some(BarViewTarget::Pages {
                        title: if decks == 1 {
                            only_title
                        } else {
                            format!("所选 {decks} 份演示")
                        },
                        pages,
                    })
                }
            } else if anchor_target.is_some() {
                anchor_target
            } else {
                // A share-record selection (inbox /
                // groups): the record is not a deck item
                // (its id is the share's, not the deck's),
                // so it plays through the page-sequence
                // target built from the record's own
                // resolved pages.
                self.showroom
                    .selected_card
                    .as_deref()
                    .and_then(|id| self.sr_resolve_item(id))
                    .and_then(|item| {
                        let pages = showroom_pages(&item);
                        (!pages.is_empty()).then(|| BarViewTarget::Pages {
                            title: s(&item, "title"),
                            pages,
                        })
                    })
            }
        } else if self.page == Page::Index {
            match self.index.stack.top() {
                IndexFrame::Overview(ov) => ov.selected.as_deref().and_then(|id| {
                    self.indexes
                        .iter()
                        .find(|index| s(index, "id") == id)
                        .map(|index| BarViewTarget::Index {
                            index_id: s(index, "id"),
                            branch: "main".into(),
                            name: s(index, "name"),
                            from: 0,
                        })
                }),
                IndexFrame::Detail(d) => {
                    let targets = d.entry_targets();
                    if targets.len() == 1 {
                        // The target resolves against the
                        // frame's view payload, not its raw
                        // detail (langviews wiring fix): in a
                        // switched language view the picked
                        // entry's counterpart row is what the
                        // wall shows, so the view opens on the
                        // counterpart version — the same
                        // source the whole-object builders
                        // and the export arm already read.
                        // Unswitched, the payload is the
                        // detail itself, byte for byte.
                        let payload = d.view_payload().0;
                        payload
                            .get("resolved_entries")
                            .and_then(Value::as_array)
                            .and_then(|entries| entries.get(targets[0]))
                            .and_then(|entry| {
                                let version = entry.get("resolved")?;
                                (i(version, "page_count") >= 1).then(|| BarViewTarget::Unit {
                                    unit_id: s(entry, "unit_id"),
                                    title: entry
                                        .get("unit_name")
                                        .and_then(Value::as_str)
                                        .filter(|name| !name.is_empty())
                                        .map(str::to_string)
                                        .unwrap_or_else(|| s(version, "name")),
                                    version: version.clone(),
                                    from: 0,
                                    single_page: false,
                                })
                            })
                    } else if targets.is_empty() {
                        let pages: i64 = d
                            .detail
                            .get("resolved_entries")
                            .and_then(Value::as_array)
                            .map(|entries| {
                                entries
                                    .iter()
                                    .map(|e| {
                                        let total = e
                                            .get("resolved")
                                            .map(|r| i(r, "page_count"))
                                            .unwrap_or(0);
                                        match e
                                            .get("entry")
                                            .and_then(|en| en.get("excerpt_slots"))
                                            .and_then(Value::as_array)
                                        {
                                            Some(slots) if !slots.is_empty() => {
                                                (slots.len() as i64).min(total)
                                            }
                                            _ => total,
                                        }
                                    })
                                    .sum()
                            })
                            .unwrap_or(0);
                        (pages >= 1).then(|| BarViewTarget::Index {
                            index_id: d.index_id.clone(),
                            branch: if d.branch.is_empty() {
                                "main".to_string()
                            } else {
                                d.branch.clone()
                            },
                            name: s(&d.detail["index"], "name"),
                            from: 0,
                        })
                    } else {
                        // Multi-select play (user ruling
                        // 2026-11-30): the picked entries play
                        // as one temporary page sequence in
                        // detail order — detail_entry_pages
                        // flattens them with excerpts applied,
                        // the #7c share resolution's own list.
                        // The flattening reads the frame's
                        // view payload (langviews wiring
                        // fix): in a switched language view
                        // the sequence is the counterpart
                        // pages the wall is showing, not the
                        // original resolution.
                        let payload = d.view_payload().0;
                        let pages = detail_entry_pages(&payload, &targets);
                        if pages.is_empty() {
                            None
                        } else {
                            Some(BarViewTarget::Pages {
                                title: s(&payload["index"], "name"),
                                pages,
                            })
                        }
                    }
                }
                _ => None,
            }
        } else if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Wall(w) => {
                    if w.multi.len() > 1 {
                        // Multi-select play (user ruling
                        // 2026-11-30): the picked blocks play
                        // as one temporary index — their latest
                        // versions' pages concatenated in WALL
                        // order (card_rects is rebuilt in display
                        // order every render; blocks the
                        // virtualized wall never built keep their
                        // selection order at the tail — the #6
                        // share resolution's own sequencing).
                        let mut ordered: Vec<String> = Vec::new();
                        for (uid, _, _) in &w.card_rects {
                            if w.multi.contains(uid) && !ordered.contains(uid) {
                                ordered.push(uid.clone());
                            }
                        }
                        for uid in &w.multi {
                            if !ordered.contains(uid) {
                                ordered.push(uid.clone());
                            }
                        }
                        let mut pages: Vec<ShowroomPage> = Vec::new();
                        let mut blocks = 0usize;
                        let mut only_title = String::new();
                        for uid in &ordered {
                            if let Some(version) = self.unit_latest_version(uid) {
                                let vp = version_pages(&version);
                                if !vp.is_empty() {
                                    blocks += 1;
                                    only_title = self.unit_name(uid);
                                    pages.extend(vp);
                                }
                            }
                        }
                        if pages.is_empty() {
                            None
                        } else {
                            Some(BarViewTarget::Pages {
                                title: if blocks == 1 {
                                    only_title
                                } else {
                                    format!("所选 {blocks} 个模块")
                                },
                                pages,
                            })
                        }
                    } else {
                        let selected = if w.multi.len() == 1 {
                            w.multi.first().cloned()
                        } else {
                            w.selected.clone()
                        };
                        selected.and_then(|uid| {
                            let version = self.unit_latest_version(&uid)?;
                            (i(&version, "page_count") >= 1).then(|| BarViewTarget::Unit {
                                unit_id: uid.clone(),
                                title: self.unit_name(&uid),
                                version,
                                from: 0,
                                // A wall card is a content
                                // block: it plays its version's
                                // pages in order (a one-page
                                // block plays its one page) —
                                // never just the first page
                                // (user ruling 2026-11-30).
                                single_page: false,
                            })
                        })
                    }
                }
                ContentFrame::Unit(st) => {
                    super::content_detail::resolve_unit_bar_version(st, &self.lang_priority_codes())
                        .and_then(|(t, non_latest)| {
                        let page_count = i(&t.version, "page_count");
                        if page_count < 1 {
                            return None;
                        }
                        let unit = st.detail.get("unit");
                        let name = unit.map(|u| s(u, "name")).unwrap_or_default();
                        let title = if non_latest {
                            let ver_tag = if s(&t.version, "status") == "working"
                                || s(&t.version, "semver").is_empty()
                            {
                                "草稿".to_string()
                            } else {
                                format!("v{}", s(&t.version, "semver"))
                            };
                            format!("{name} · {ver_tag}")
                        } else {
                            name
                        };
                        // A picked page plays alone (user
                        // ruling 2026-11-30: in #101 a clicked
                        // page of a version opens by itself —
                        // the Normal view holds just that page);
                        // with no page picked the whole version
                        // plays in order. The pick indexes the
                        // SHOWN version and a version-card pick
                        // clears it, so it never disagrees with
                        // the bar version resolved above (the
                        // resolve_unit_share invariant); an
                        // out-of-range pick falls back to the
                        // whole version instead of a wrong page.
                        let single = st
                            .selected_page
                            .filter(|slot| *slot < page_count as usize);
                        Some(BarViewTarget::Unit {
                            unit_id: st.unit_id.clone(),
                            title,
                            version: t.version,
                            from: single.unwrap_or(0),
                            single_page: single.is_some(),
                        })
                    })
                }
            }
        } else {
            None
        }
    }

    /// The one group-A view （缩略 100 / 备注 101 / 普通
    /// 104) the user is actually looking at on the current
    /// page, if any — the three view buttons' selected
    /// states all read this single arbitration (user
    /// ruling 2026-12-01 14:12: the three are mutually
    /// exclusive, at most one is lit, and the lit one
    /// follows the view the click switched to). The order
    /// mirrors the render arbitration (shell.rs
    /// workspace_ui): a slot view homed on this page
    /// covers the page body — thumbnails first, then
    /// notes, then normal — and only when no slot covers
    /// the page does the host page's own face count: the
    /// content detail's native deck view, or the deck
    /// page itself on the showroom page (the deck page IS
    /// the thumbnails view, ruling 2026-12-01). The show
    /// group (102 / 103) is separate and never reads or
    /// feeds this value.
    fn lit_view(&self) -> Option<ViewKind> {
        if self.seq_thumbs_here() {
            return Some(ViewKind::Thumbnails);
        }
        if self.notes_here() {
            return Some(ViewKind::Notes);
        }
        if self.normal_here() {
            return Some(ViewKind::Normal);
        }
        match self.top_unit_deck_view() {
            UnitDeckView::Thumbnails => return Some(ViewKind::Thumbnails),
            UnitDeckView::Notes => return Some(ViewKind::Notes),
            UnitDeckView::Detail => {}
        }
        if self.page == Page::Showroom
            && matches!(self.showroom.stack.top(), SrFrame::Deck(_))
        {
            return Some(ViewKind::Thumbnails);
        }
        None
    }

    /// The surface a paste-button press lands on, spelled
    /// for the paste log (pastefix2b): the frame the bar is
    /// serving when the press is handled, so a logged click
    /// can be read against the landing clip_paste chose.
    fn paste_click_frame(&self) -> String {
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Wall(_) => format!(
                    "Content/Wall folder={:?}",
                    self.content.folder_filter
                ),
                ContentFrame::Unit(_) => "Content/Unit".to_string(),
                _ => "Content/Other".to_string(),
            },
            Page::Index => match self.index.stack.top() {
                IndexFrame::Overview(_) => "Index/Overview".to_string(),
                IndexFrame::Detail(_) => "Index/Detail".to_string(),
                _ => "Index/Other".to_string(),
            },
            Page::Showroom => format!("Showroom zone={}", self.showroom.zone),
            other => format!("Other {}", other.label()),
        }
    }

    pub(super) fn page_footer(&mut self, ui: &mut egui::Ui) {
        // Bar height = the tool row's 36 (user ruling
        // 2026-11-30: the two fixed bars read uneven while the
        // deck bar stood taller). The separator below is drawn
        // at this bar's own top edge (r.min.y + 0.5), so it
        // follows the bar to its new height unchanged.
        egui::Panel::bottom("deck_bar")
            .exact_size(36.0)
            .frame(egui::Frame::NONE.fill(palette_color(PANEL_BG)))
            .show_separator_line(false)
            .show(ui, |ui| {
                let r = ui.max_rect();
                ui.painter().hline(
                    r.x_range(),
                    r.min.y + 0.5,
                    egui::Stroke::new(1.0, palette_color(SEPARATOR)),
                );
                ui.horizontal_centered(|ui| {
                    ui.add_space(22.0);
                    // Page-number chip (prototype #pageIdChip):
                    // the deck bar's first element, at its left
                    // end, ahead of the clipboard chip and the
                    // action group. Its number and name come
                    // from page_identity(), the single resolver.
                    // (User ruling 2026-11-27, final seat: the
                    // bottom bar's left. A content-column header
                    // strip tried earlier the same day was
                    // superseded; the strip is gone.)
                    // Prototype #pageIdChip form: a quiet badge
                    // reading "#N"; pages the user has not
                    // numbered (client-only pages, provisional
                    // default) read their page name instead.
                    let identity = self.page_identity();
                    let text = match &identity.no {
                        Some(no) => format!("#{no}"),
                        None => identity.name.clone(),
                    };
                    let font = egui::FontId::proportional(11.5);
                    let galley = ui.painter().layout_no_wrap(
                        text.clone(),
                        font.clone(),
                        palette_color(TEXT_WEAK),
                    );
                    let (badge, resp) = ui.allocate_exact_size(
                        egui::vec2(galley.size().x + 16.0, 26.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect(
                        badge,
                        6.0,
                        palette_color(HOVER_BG),
                        egui::Stroke::new(1.0, palette_color(FIELD_BORDER)),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter().text(
                        badge.center(),
                        egui::Align2::CENTER_CENTER,
                        text,
                        font,
                        palette_color(TEXT_WEAK),
                    );
                    match &identity.no {
                        Some(no) => {
                            resp.on_hover_text(format!("当前页面编号 {no} · {}", identity.name))
                        }
                        None => resp.on_hover_text(format!("当前页 · {}", identity.name)),
                    };
                    // 已选计数 (user ruling 2026-11-30): the
                    // selection count moved out of the deck-bar
                    // action group to the bar's left end,
                    // immediately right of the page-number chip
                    // (the chip stays the bar's first element;
                    // the clipboard chip below follows the
                    // count). Same sets, text and rule as the
                    // group's label had: the content wall's
                    // multi set reads 已选 N 个模块, the index
                    // detail's effective entry set reads
                    // 已选 N 个条目, and the label renders only
                    // while a selection exists — no selection,
                    // no count (there is no 已选 0 state). The
                    // overview and showroom multi sets (same-day
                    // selection-model extension) read
                    // 已选 N 个索引 / 已选 N 份演示 here too, so
                    // every wall's count sits at this one spot.
                    let sel_count = if self.page == Page::Content {
                        match self.content.stack.top() {
                            ContentFrame::Wall(w) if !w.multi.is_empty() => {
                                Some(format!("已选 {} 个模块", w.multi.len()))
                            }
                            ContentFrame::Unit(st) => {
                                // #31 page faces: the page
                                // multi-selection counts here
                                // too, resolved against the
                                // shown version.
                                let shown = crate::content_detail::unit_wall_shown_version(
                                    st,
                                    &self.lang_priority_codes(),
                                );
                                let pc = shown
                                    .as_ref()
                                    .map(|v| i(v, "page_count").max(0) as usize)
                                    .unwrap_or(0);
                                let targets =
                                    crate::content_detail::unit_page_targets(st, pc);
                                if targets.is_empty() {
                                    None
                                } else {
                                    Some(format!("已选 {} 页", targets.len()))
                                }
                            }
                            _ => None,
                        }
                    } else if self.page == Page::Index {
                        let targets = self.idx_entry_targets();
                        if !targets.is_empty() {
                            Some(format!("已选 {} 个条目", targets.len()))
                        } else if let IndexFrame::Overview(ov) = self.index.stack.top() {
                            // Overview multi set (selection
                            // model everywhere, 2026-11-30): the
                            // same count the deck-bar group label
                            // carried for this wall.
                            if ov.multi.is_empty() {
                                None
                            } else {
                                Some(format!("已选 {} 个索引", ov.multi.len()))
                            }
                        } else {
                            None
                        }
                    } else if self.page == Page::Showroom {
                        // Showroom wall multi set (same
                        // 2026-11-30 model extension).
                        if matches!(self.showroom.stack.top(), SrFrame::Wall)
                            && !self.showroom.multi.is_empty()
                        {
                            Some(format!("已选 {} 份演示", self.showroom.multi.len()))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(text) = sel_count {
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(text).color(palette_color(TEXT_WEAK)));
                    }
                    // PPT clipboard chip (prototype #deckBar's
                    // left-side tray chip): shown only while the
                    // clipboard holds pages; the text is the
                    // clipboard package's clip_badge().
                    if let Some(clip) = self.clip_badge() {
                        ui.add_space(8.0);
                        let font = egui::FontId::proportional(11.5);
                        let galley = ui.painter().layout_no_wrap(
                            clip.clone(),
                            font.clone(),
                            palette_color(TEXT_WEAK),
                        );
                        let (chip, _) = ui.allocate_exact_size(
                            egui::vec2(galley.size().x + 16.0, 26.0),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect(
                            chip,
                            6.0,
                            palette_color(HOVER_BG),
                            egui::Stroke::new(1.0, palette_color(FIELD_BORDER)),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().text(
                            chip.center(),
                            egui::Align2::CENTER_CENTER,
                            clip,
                            font,
                            palette_color(TEXT_WEAK),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(22.0);
                        self.deckbar_actions(ui);
                    });
                });
            });
    }
}
